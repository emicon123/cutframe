import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  type ClipValues_Serialize,
  type EffectInfo_Serialize,
  type EffectInstanceView_Serialize,
  type LutView,
  mockCommands,
  type ParamInfo_Serialize,
  type UserPreset,
} from "@/bindings";
import { useLibraryStore } from "@/features/library/libraryStore";
import { usePresetStore } from "@/features/looks/presetStore";
import { t } from "@/i18n";
import { dialogQueue } from "@/lib/dialogs";
import { setPlayhead } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { clearSelection, setSelection } from "@/stores/selectionStore";

import { Inspector } from "./Inspector";
import { clip, projectState, S, track, visual } from "./testProject";

let calls: [string, unknown][];
let evaluated: ClipValues_Serialize;

const tf = t.inspector.filter;
const ta = t.inspector.adjust;

function param(id: string, min = -1, max = 1, value = 0): ParamInfo_Serialize {
  return {
    id,
    name: { en: id },
    spec: { type: "float", min, max, step: null },
    default: value,
    animatable: true,
    ui: "slider",
    unit: "percent",
  };
}

function pkg(
  id: string,
  kind: EffectInfo_Serialize["kind"],
  category: string,
  params: ParamInfo_Serialize[] = [],
): EffectInfo_Serialize {
  return {
    id,
    version: 1,
    kind,
    category,
    name: { en: id },
    description: null,
    tags: {},
    params,
    preview: null,
    defaultDuration: null,
    looping: false,
    textOnly: false,
    matte: false,
    faces: false,
    slots: [],
    hidden: false,
  };
}

const EFFECTS = [
  pkg("adjust", "adjust", "adjust", [
    param("exposure"),
    param("contrast"),
    param("fade", 0, 1),
    param("lutAmount", 0, 1, 1),
  ]),
  pkg("mono-noir", "filter", "blackWhite"),
  pkg("warm-film", "filter", "warm"),
];

function instance(
  id: string,
  effect: string,
  overrides: Partial<EffectInstanceView_Serialize> = {},
): EffectInstanceView_Serialize {
  return {
    id,
    effect: { id: effect, version: 1 },
    enabled: true,
    mix: { value: 1 },
    params: {},
    lut: null,
    region: null,
    missing: false,
    ...overrides,
  };
}

const LUTS: LutView[] = [
  { id: "lut-1", name: "Teal", path: "C:\\luts\\teal.cube", missing: true },
  { id: "lut-2", name: "Warm", path: "C:\\luts\\warm.cube", missing: false },
];

function show(clips = [clip("video", { visual: visual() })], selected = ["video"]) {
  const state = projectState([track("main", "video", clips)]);
  state.project.luts = LUTS;
  useProjectStore.setState({ state });
  act(() => setSelection(selected));
  render(<Inspector />);
}

const region = (name: string) => within(screen.getByRole("region", { name }));
const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 30)));
const sent = (name: string) => calls.filter(([command]) => command === name).map(([, args]) => args);

/** Types `text` into a field and leaves it: one commit. */
function type(testId: string, text: string) {
  const field = screen.getByTestId(testId);
  fireEvent.change(field, { target: { value: text } });
  fireEvent.blur(field);
}

const PRESETS: UserPreset[] = [
  { id: "p1", name: "Vlog", effect: { id: "adjust", version: 1 }, params: { exposure: 0.2 } },
];

beforeEach(() => {
  calls = [];
  evaluated = { visual: null, volume: null, effects: [] };
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  useLibraryStore.setState({ effects: EFFECTS, status: "ready" });
  usePresetStore.setState({ presets: null, loading: false });
  const record = (name: string) => (args: unknown) => (calls.push([name, args]), null);
  mockCommands({
    addEffect: record("addEffect"),
    removeEffects: record("removeEffects"),
    setEffectEnabled: record("setEffectEnabled"),
    setEffectParam: record("setEffectParam"),
    resetEffect: record("resetEffect"),
    autoAdjust: record("autoAdjust"),
    applyEffectToAll: record("applyEffectToAll"),
    setEffectLut: record("setEffectLut"),
    importLut: (args) => (calls.push(["importLut", args]), "lut-3"),
    relinkLut: record("relinkLut"),
    applyPreset: record("applyPreset"),
    listPresets: () => PRESETS,
    savePreset: (args) => {
      calls.push(["savePreset", args]);
      return [...PRESETS, { id: "p2", name: "New", effect: { id: "adjust", version: 1 }, params: {} }];
    },
    deletePreset: (args) => (calls.push(["deletePreset", args]), []),
    toggleKeyframe: record("toggleKeyframe"),
    removeKeyframes: record("removeKeyframes"),
    evaluateClip: (args) => (calls.push(["evaluateClip", args]), evaluated),
    cancelGesture: () => null,
  });
});

afterEach(() => {
  act(() => {
    clearSelection();
    setPlayhead(0);
  });
  dialogQueue.clear();
  vi.unstubAllEnvs();
  useProjectStore.setState({ state: null });
  vi.unstubAllGlobals();
});

describe("Filter tab (F2.28, F2.33)", () => {
  it("puts a filter on the selected clips and shows it selected", async () => {
    show();
    fireEvent.click(screen.getByTestId("inspector-filter-mono-noir"));
    await settle();
    expect(sent("addEffect")).toEqual([
      { clips: ["video"], effect: "mono-noir", settings: null, index: null },
    ]);
    expect(screen.getByTestId("inspector-filter-none").getAttribute("aria-pressed")).toBe("true");
  });

  it("marks the current filter, removes it with None and sends the intensity with the playhead", async () => {
    show([
      clip("video", { visual: visual(), effects: [instance("f1", "warm-film", { mix: { value: 0.5 } })] }),
    ]);
    act(() => setPlayhead(S / 2));
    expect(screen.getByTestId("inspector-filter-warm-film").getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId<HTMLInputElement>("inspector-filter-intensity").value).toBe("50");

    type("inspector-filter-intensity", "80");
    fireEvent.click(screen.getByTestId("inspector-filter-none"));
    fireEvent.click(screen.getByTestId("inspector-filter-apply-all"));
    await settle();
    expect(sent("setEffectParam")).toEqual([
      { refs: [{ clip: "video", effect: "f1" }], param: "mix", value: 0.8, at: S / 2, phase: "commit" },
    ]);
    expect(sent("removeEffects")).toEqual([{ refs: [{ clip: "video", effect: "f1" }] }]);
    expect(sent("applyEffectToAll")).toEqual([{ source: { clip: "video", effect: "f1" }, at: S / 2 }]);
  });

  it("adds an intensity keyframe from the diamond", () => {
    show([clip("video", { visual: visual(), effects: [instance("f1", "warm-film")] })]);
    act(() => setPlayhead(S / 2));
    fireEvent.click(region(tf.title).getByTestId("look-keyframe-mix"));
    expect(sent("toggleKeyframe")).toEqual([
      { targets: [{ clip: "video", target: { kind: "effect", effect: "f1", param: "mix" } }], at: S / 2 },
    ]);
  });
});

describe("Adjust tab (F2.29-F2.32)", () => {
  it("builds the groups from the package and sends a typed value", async () => {
    show([clip("video", { visual: visual(), effects: [instance("a1", "adjust")] })]);
    const adjust = region(ta.title);
    expect(adjust.getByTestId("inspector-adjust-group-light")).toBeTruthy();
    expect(adjust.getByTestId("inspector-adjust-group-tone")).toBeTruthy();
    expect(adjust.queryByTestId("inspector-adjust-group-colour")).toBeNull();

    type("inspector-adjust-exposure", "25");
    await settle();
    expect(sent("setEffectParam")).toEqual([
      { refs: [{ clip: "video", effect: "a1" }], param: "exposure", value: 0.25, at: 0, phase: "commit" },
    ]);
  });

  it("adds adjust with the typed value on a clip without one", async () => {
    show();
    type("inspector-adjust-contrast", "-40");
    await settle();
    expect(sent("addEffect")).toEqual([
      { clips: ["video"], effect: "adjust", settings: { params: { contrast: -0.4 } }, index: null },
    ]);
    expect(sent("setEffectParam")).toEqual([]);
  });

  it("shows a keyframed parameter's evaluated value", async () => {
    const keyed = instance("a1", "adjust", {
      params: { exposure: { value: 0, keyframes: [{ time: 0, value: 0, easing: "linear" }] } },
    });
    evaluated = {
      visual: null,
      volume: null,
      effects: [{ effect: "a1", mix: 1, params: { exposure: 0.33 } }],
    };
    show([clip("video", { visual: visual(), effects: [keyed] })]);
    await settle();
    expect(screen.getByTestId<HTMLInputElement>("inspector-adjust-exposure").value).toBe("33");
    expect(screen.getByTestId("look-keyframe-exposure").dataset.state).toBe("on");
  });

  it("runs Auto, Reset and Apply to all", async () => {
    show([clip("video", { visual: visual(), effects: [instance("a1", "adjust")] })]);
    act(() => setPlayhead(S));
    fireEvent.click(screen.getByTestId("inspector-adjust-auto"));
    fireEvent.click(screen.getByTestId("inspector-adjust-reset"));
    fireEvent.click(screen.getByTestId("inspector-adjust-apply-all"));
    await settle();
    expect(sent("autoAdjust")).toEqual([{ clips: ["video"], at: S }]);
    expect(sent("resetEffect")).toEqual([{ refs: [{ clip: "video", effect: "a1" }] }]);
    expect(sent("applyEffectToAll")).toEqual([{ source: { clip: "video", effect: "a1" }, at: S }]);
  });

  it("does not offer Auto on a colour card", () => {
    show(
      [
        clip("color", {
          visual: visual(),
          audio: null,
          source: { kind: "color", color: "#ff0000ff" },
        }),
      ],
      ["color"],
    );
    expect(screen.getByTestId<HTMLButtonElement>("inspector-adjust-auto").disabled).toBe(true);
  });
});

describe("LUT picker (F2.36)", () => {
  it("chooses a project LUT and flags a missing one with Locate", async () => {
    vi.stubEnv("VITE_E2E", "1");
    show([clip("video", { visual: visual(), effects: [instance("a1", "adjust", { lut: "lut-1" })] })]);
    expect(screen.getByTestId("inspector-adjust-lut-missing")).toBeTruthy();

    fireEvent.change(screen.getByTestId("inspector-adjust-lut"), { target: { value: "lut-2" } });
    dialogQueue.push({ kind: "open", value: "D:\\luts\\teal.cube" });
    fireEvent.click(screen.getByTestId("inspector-adjust-locate-lut"));
    await settle();
    dialogQueue.push({ kind: "open", value: "D:\\luts\\new.cube" });
    fireEvent.click(screen.getByTestId("inspector-adjust-import-lut"));
    await settle();
    expect(sent("setEffectLut")).toEqual([{ clips: ["video"], lut: "lut-2" }]);
    expect(sent("relinkLut")).toEqual([{ id: "lut-1", path: "D:\\luts\\teal.cube" }]);
    expect(sent("importLut")).toEqual([{ clips: ["video"], path: "D:\\luts\\new.cube" }]);
  });

  it("has no missing badge for a LUT that is there", () => {
    show([clip("video", { visual: visual(), effects: [instance("a1", "adjust", { lut: "lut-2" })] })]);
    expect(screen.queryByTestId("inspector-adjust-lut-missing")).toBeNull();
  });
});

describe("presets (F2.35)", () => {
  it("lists, applies, saves and deletes presets", async () => {
    show([clip("video", { visual: visual(), effects: [instance("a1", "adjust")] })]);
    await settle();
    fireEvent.click(screen.getByRole("button", { name: ta.applyPreset("Vlog") }));
    expect(sent("applyPreset")).toEqual([{ clips: ["video"], id: "p1" }]);

    fireEvent.click(screen.getByTestId("inspector-adjust-save-preset"));
    const name = screen.getByTestId("inspector-adjust-preset-name");
    expect(screen.getByTestId<HTMLButtonElement>("inspector-adjust-preset-save").disabled).toBe(true);
    fireEvent.change(name, { target: { value: "  New  " } });
    fireEvent.click(screen.getByTestId("inspector-adjust-preset-save"));
    await settle();
    expect(sent("savePreset")).toEqual([{ source: { clip: "video", effect: "a1" }, at: 0, name: "New" }]);
    expect(screen.getByRole("button", { name: ta.applyPreset("New") })).toBeTruthy();
    expect(screen.queryByTestId("inspector-adjust-preset-name")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: ta.deletePreset("Vlog") }));
    await settle();
    expect(sent("deletePreset")).toEqual([{ id: "p1" }]);
    expect(screen.getByText(ta.noPresets)).toBeTruthy();
  });

  it("cannot save a preset before the clip has adjust", () => {
    show();
    expect(screen.getByTestId<HTMLButtonElement>("inspector-adjust-save-preset").disabled).toBe(true);
  });
});

describe("adjustment clips (F2.34)", () => {
  it("show only the Filter, Adjust and Effects tabs besides Clip", () => {
    const state = projectState([
      track("main", "video", [clip("video", { visual: visual() })]),
      track("fx", "adjustment", [
        clip("layer", {
          source: { kind: "adjustment" },
          audio: null,
          visual: null,
          effects: [instance("a1", "adjust")],
        }),
      ]),
    ]);
    useProjectStore.setState({ state });
    act(() => setSelection(["layer"]));
    render(<Inspector />);
    const titles = screen.getAllByRole("heading", { level: 3 }).map((heading) => heading.textContent);
    expect(titles).toEqual([tf.title, ta.title, t.inspector.effects.title, t.inspector.clipSection]);
    expect(screen.getByTestId<HTMLButtonElement>("inspector-adjust-auto").disabled).toBe(true);
    // Apply to all copies from a clip that draws; an adjustment clip does not.
    expect(screen.getByTestId<HTMLButtonElement>("inspector-adjust-apply-all").disabled).toBe(true);
  });
});
