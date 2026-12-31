import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type EffectInfo_Serialize, type EffectInstanceView_Serialize, mockCommands } from "@/bindings";
import { useLibraryStore } from "@/features/library/libraryStore";
import { t } from "@/i18n";
import { setPlayhead } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { clearSelection, setSelection } from "@/stores/selectionStore";

import { Inspector } from "./Inspector";
import { clip, projectState, track, visual } from "./testProject";

let calls: [string, unknown][];

function pkg(
  id: string,
  params: EffectInfo_Serialize["params"] = [],
  kind: EffectInfo_Serialize["kind"] = "effect",
) {
  return {
    id,
    version: 1,
    kind,
    category: "basic",
    name: { en: id.toUpperCase(), pl: `${id} pl` },
    description: null,
    tags: {},
    params,
    preview: null,
    defaultDuration: null,
    slots: [],
    looping: false,
    textOnly: false,
    matte: false,
    faces: false,
    hidden: false,
  } satisfies EffectInfo_Serialize;
}

const SHAKE = pkg("shake", [
  {
    id: "amount",
    name: { en: "Distance" },
    spec: { type: "float", min: 0, max: 0.15, step: 0.005 },
    default: 0.03,
    animatable: true,
    ui: "slider",
    unit: "fraction",
  },
  {
    id: "mode",
    name: { en: "Mode" },
    spec: {
      type: "choice",
      options: [
        { id: "soft", name: { en: "Soft" } },
        { id: "hard", name: { en: "Hard" } },
      ],
    },
    default: "soft",
    animatable: false,
    ui: null,
    unit: null,
  },
  {
    id: "center",
    name: { en: "Centre" },
    spec: { type: "point" },
    default: { x: 0.5, y: 0.5 },
    animatable: true,
    ui: null,
    unit: null,
  },
]);

function instance(id: string, effect: string, enabled = true): EffectInstanceView_Serialize {
  return {
    id,
    effect: { id: effect, version: 1 },
    enabled,
    mix: { value: 1 },
    params: {},
    lut: null,
    region: null,
    missing: false,
  };
}

function show(effects: EffectInstanceView_Serialize[] = []) {
  useProjectStore.setState({
    state: projectState([track("main", "video", [clip("video", { visual: visual(), effects })])]),
  });
  act(() => setSelection(["video"]));
  render(<Inspector />);
}

const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 30)));
const sent = (name: string) => calls.filter(([command]) => command === name).map(([, args]) => args);

beforeEach(() => {
  calls = [];
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  useLibraryStore.setState({
    effects: [SHAKE, pkg("vhs"), pkg("warm-film", [], "filter")],
    status: "ready",
  });
  const record = (name: string) => (args: unknown) => (calls.push([name, args]), null);
  mockCommands({
    addEffect: record("addEffect"),
    removeEffects: record("removeEffects"),
    moveEffect: record("moveEffect"),
    setEffectEnabled: record("setEffectEnabled"),
    setEffectParam: record("setEffectParam"),
    resetEffect: record("resetEffect"),
    evaluateClip: () => ({ visual: null, volume: null, effects: [] }),
    cancelGesture: () => null,
  });
});

afterEach(() => {
  act(() => {
    clearSelection();
    setPlayhead(0);
  });
  useProjectStore.setState({ state: null });
  vi.unstubAllGlobals();
});

describe("Effects (F2.38-F2.41)", () => {
  it("adds an effect from the menu to the end of the stack", async () => {
    show();
    expect(screen.getByTestId("inspector-effects-empty")).toBeTruthy();
    const add = screen.getByTestId<HTMLSelectElement>("inspector-effects-add");
    // Only effect packages are offered, not filters.
    expect([...add.options].map((option) => option.value)).toEqual(["", "shake", "vhs"]);
    fireEvent.change(add, { target: { value: "vhs" } });
    await settle();
    expect(sent("addEffect")).toEqual([{ clips: ["video"], effect: "vhs", settings: null, index: null }]);
  });

  it("keeps a retouch effect folded: its settings are in the Retouch section", () => {
    useLibraryStore.setState({ effects: [{ ...SHAKE, id: "makeup", category: "retouch", faces: true }] });
    show([instance("m", "makeup")]);
    expect(screen.queryByTestId("inspector-effect-0-param-amount")).toBeNull();
    fireEvent.click(screen.getAllByRole("button", { name: /^Show the settings of/ })[0] as HTMLElement);
    expect(screen.getByTestId("inspector-effect-0-param-amount")).toBeTruthy();
    expect(screen.queryByTestId("inspector-effect-0-mix")).toBeNull();
  });

  it("lists the stack without the filter and reorders, toggles and removes", async () => {
    show([instance("s", "shake"), instance("f", "warm-film"), instance("v", "vhs", false)]);
    const rows = screen.getByTestId("inspector-effects-stack").querySelectorAll("li[data-effect]");
    expect([...rows].map((row) => row.getAttribute("data-effect"))).toEqual(["shake", "vhs"]);
    expect(screen.getByTestId<HTMLButtonElement>("inspector-effect-0-up").disabled).toBe(true);
    expect(screen.getByTestId<HTMLButtonElement>("inspector-effect-1-down").disabled).toBe(true);
    fireEvent.click(screen.getByTestId("inspector-effect-1-up"));
    fireEvent.click(screen.getByTestId("inspector-effect-0-down"));
    fireEvent.click(screen.getByTestId("inspector-effect-1-enabled"));
    fireEvent.click(screen.getByLabelText(t.inspector.effects.remove("SHAKE")));
    await settle();
    expect(sent("moveEffect")).toEqual([
      { effect: { clip: "video", effect: "v" }, index: 0 },
      { effect: { clip: "video", effect: "s" }, index: 2 },
    ]);
    expect(sent("setEffectEnabled")).toEqual([{ refs: [{ clip: "video", effect: "v" }], enabled: true }]);
    expect(sent("removeEffects")).toEqual([{ refs: [{ clip: "video", effect: "s" }] }]);
  });

  it("edits parameters with widgets from the manifest", async () => {
    show([instance("s", "shake")]);
    const ref = [{ clip: "video", effect: "s" }];
    fireEvent.change(screen.getByTestId("inspector-effect-0-param-mode"), { target: { value: "hard" } });
    await settle();
    const amount = screen.getByTestId<HTMLInputElement>("inspector-effect-0-param-amount");
    fireEvent.change(amount, { target: { value: "0.1" } });
    fireEvent.blur(amount);
    await settle();
    const x = screen.getByTestId<HTMLInputElement>("inspector-effect-0-param-center-x");
    fireEvent.change(x, { target: { value: "25" } });
    fireEvent.blur(x);
    await settle();
    fireEvent.click(screen.getByTestId("inspector-effect-0-reset"));
    await settle();
    expect(sent("setEffectParam")).toEqual([
      { refs: ref, param: "mode", value: "hard", at: 0, phase: "commit" },
      { refs: ref, param: "amount", value: 0.1, at: 0, phase: "commit" },
      { refs: ref, param: "center", value: { x: 0.25, y: 0.5 }, at: 0, phase: "commit" },
    ]);
    expect(sent("resetEffect")).toEqual([{ refs: ref }]);
    // The choice is not animatable; numbers and the point have diamonds.
    expect(screen.queryByTestId("inspector-effect-0-param-mode-keyframe")).toBeNull();
    expect(screen.getByTestId("inspector-effect-0-param-amount-keyframe")).toBeTruthy();
    expect(screen.getByTestId("inspector-effect-0-mix-keyframe")).toBeTruthy();
  });

  it("shows an uninstalled effect so it can be removed", () => {
    show([instance("g", "gone")]);
    expect(screen.getByText(t.inspector.effects.missing)).toBeTruthy();
    expect(screen.queryByTestId("inspector-effect-0-mix")).toBeNull();
  });
});
