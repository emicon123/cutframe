import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  type ClipView_Serialize,
  type EffectInfo_Serialize,
  mockCommands,
  type ParamInfo_Serialize,
} from "@/bindings";
import { useLibraryStore } from "@/features/library/libraryStore";
import { t } from "@/i18n";
import { useProjectStore } from "@/stores/projectStore";
import { clearSelection, setCutSelection } from "@/stores/selectionStore";

import { Inspector } from "./Inspector";
import { clip, projectState, S, track } from "./testProject";

const tt = t.inspector.transition;
let calls: [string, unknown][];

const direction: ParamInfo_Serialize = {
  id: "direction",
  name: { en: "Direction" },
  spec: {
    type: "choice",
    options: [
      { id: "left", name: { en: "Left" } },
      { id: "right", name: { en: "Right" } },
    ],
  },
  default: "left",
  animatable: false,
  ui: null,
  unit: null,
};

function pkg(id: string, category: string, params: ParamInfo_Serialize[] = []): EffectInfo_Serialize {
  return {
    id,
    version: 1,
    kind: "transition",
    category,
    name: { en: id },
    description: null,
    tags: {},
    params,
    preview: null,
    defaultDuration: S / 2,
    looping: false,
    textOnly: false,
    matte: false,
    faces: false,
    slots: [],
    hidden: false,
  };
}

const EFFECTS = [pkg("cross-dissolve", "basic"), pkg("push", "slide", [direction])];

const fade = (effect = "cross-dissolve", params: Record<string, string> = {}) => ({
  effect: { id: effect, version: 1 },
  duration: S / 2,
  params,
  missing: false,
});

const handles = { before: 10 * S, after: 10 * S };

/** Three touching clips on the main track and a lone one after a gap. */
function show(first: Partial<ClipView_Serialize>, selected = "a") {
  const clips = [
    clip("a", { start: 0, handles, ...first }),
    clip("b", { start: 2 * S, handles }),
    clip("c", { start: 4 * S, handles }),
    clip("d", { start: 8 * S, handles }),
  ];
  useProjectStore.setState({ state: projectState([track("main", "video", clips)]) });
  act(() => setCutSelection({ clip: selected }));
  render(<Inspector />);
}

const sent = (name: string) => calls.filter(([command]) => command === name).map(([, args]) => args);
const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 30)));

beforeEach(() => {
  calls = [];
  useLibraryStore.setState({ effects: EFFECTS, status: "ready" });
  const record = (name: string) => (args: unknown) => (calls.push([name, args]), null);
  mockCommands({
    setTransition: record("setTransition"),
    setTransitionDuration: record("setTransitionDuration"),
    setTransitionParam: record("setTransitionParam"),
    cancelGesture: () => (calls.push(["cancelGesture", null]), null),
  });
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) =>
    setTimeout(() => callback(0), 0),
  );
});

afterEach(() => {
  clearSelection();
  useProjectStore.setState({ state: null });
  vi.unstubAllGlobals();
});

describe("transition inspector", () => {
  it("offers the packages on a plain cut and puts the picked one on it", async () => {
    show({});
    expect(screen.getByText(tt.plainCut)).toBeTruthy();
    fireEvent.click(screen.getByTestId("inspector-transition-package-push"));
    await settle();
    expect(sent("setTransition")).toEqual([{ clips: ["a"], effect: "push", duration: null, params: null }]);
  });

  it("sends a typed duration as one commit, snapped to frames", async () => {
    show({ transition: fade() });
    const field = screen.getByTestId("inspector-transition-duration");
    expect((field as HTMLInputElement).value).toBe("0.5");
    fireEvent.change(field, { target: { value: "1.01" } });
    fireEvent.blur(field);
    await settle();
    // 30 fps: 1.01 s is 30.3 frames, so 30 frames = 1 s.
    expect(sent("setTransitionDuration")).toEqual([{ clip: "a", duration: S, phase: "commit" }]);
  });

  it("builds the parameters from ParamInfo and commits a choice", async () => {
    show({ transition: fade("push") });
    const select = screen.getByTestId("inspector-transition-param-direction");
    expect((select as HTMLSelectElement).value).toBe("left");
    fireEvent.change(select, { target: { value: "right" } });
    await settle();
    expect(sent("setTransitionParam")).toEqual([
      { clips: ["a"], param: "direction", value: "right", phase: "commit" },
    ]);
  });

  it("applies to every cut of the track with its parameters in one call", async () => {
    show({ transition: fade("push", { direction: "right" }) });
    fireEvent.click(screen.getByTestId("inspector-transition-apply-all"));
    await settle();
    expect(sent("setTransition")).toEqual([
      { clips: ["a", "b"], effect: "push", duration: S / 2, params: { direction: "right" } },
    ]);
    expect(sent("setTransitionParam")).toEqual([]);
  });

  it("removes the transition", async () => {
    show({ transition: fade() });
    fireEvent.click(screen.getByTestId("inspector-transition-remove"));
    await settle();
    expect(sent("setTransition")).toEqual([{ clips: ["a"], effect: null, duration: null, params: null }]);
  });

  it("notes a missing package and media that runs out", () => {
    show({ transition: { ...fade("gone"), missing: true }, handles: { before: 0, after: 0 } });
    expect(screen.getByText(tt.missing)).toBeTruthy();
    expect(screen.getByText(tt.held)).toBeTruthy();
    expect(screen.getByTestId("inspector-transition-name").textContent).toBe("gone");
  });
});
