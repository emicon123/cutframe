import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  type CurveDomain,
  type EffectInfo_Serialize,
  type EffectInstanceView_Serialize,
  mockCommands,
  type ParamInfo_Serialize,
  type Vec2,
} from "@/bindings";
import { useLibraryStore } from "@/features/library/libraryStore";
import { useProjectStore } from "@/stores/projectStore";
import { clearSelection, setSelection } from "@/stores/selectionStore";

import { Inspector } from "./Inspector";
import { clip, projectState, track, visual } from "./testProject";

let calls: [string, unknown][];

const slider = (id: string): ParamInfo_Serialize => ({
  id,
  name: { en: id },
  spec: { type: "float", min: -1, max: 1, step: null },
  default: 0,
  animatable: true,
  ui: "slider",
  unit: "percent",
});
const curve = (id: string, domain: CurveDomain): ParamInfo_Serialize => ({
  id,
  name: { en: id },
  spec: { type: "curve", domain },
  default: [],
  animatable: false,
  ui: null,
  unit: null,
});
const ADJUST: EffectInfo_Serialize = {
  id: "adjust",
  version: 1,
  kind: "adjust",
  category: "adjust",
  name: { en: "Adjust" },
  description: null,
  tags: {},
  params: [
    slider("exposure"),
    ...["Red", "Green"].flatMap((c) => ["Hue", "Sat", "Lum"].map((v) => slider(`hsl${c}${v}`))),
    curve("curveMaster", "tone"),
    curve("curveHueSat", "hue"),
  ],
  preview: null,
  defaultDuration: null,
  looping: false,
  textOnly: false,
  matte: false,
  faces: false,
  slots: [],
  hidden: false,
};

function adjust(params: EffectInstanceView_Serialize["params"] = {}): EffectInstanceView_Serialize {
  return {
    id: "a1",
    effect: { id: "adjust", version: 1 },
    enabled: true,
    mix: { value: 1 },
    params,
    lut: null,
    region: null,
    missing: false,
  };
}

function show(effects: EffectInstanceView_Serialize[], group: "hsl" | "curves") {
  const clips = [clip("video", { visual: visual(), effects })];
  useProjectStore.setState({ state: projectState([track("main", "video", clips)]) });
  act(() => setSelection(["video"]));
  render(<Inspector />);
  fireEvent.click(screen.getByTestId(`inspector-adjust-group-${group}`));
}

const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 40)));
const sent = (name: string) => calls.filter(([command]) => command === name).map(([, args]) => args);
const setCurve = (param: string, value: Vec2[], phase = "commit") => ({
  refs: [{ clip: "video", effect: "a1" }],
  param,
  value,
  at: 0,
  phase,
});
const point = (index: number) => screen.getByTestId(`adjust-curve-point-${index}`);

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
  HTMLElement.prototype.setPointerCapture = vi.fn();
  // The graph is 200 × 200 px at (0, 0).
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 200, 200));
  useLibraryStore.setState({ effects: [ADJUST], status: "ready" });
  const record = (name: string) => (args: unknown) => (calls.push([name, args]), null);
  mockCommands({
    addEffect: record("addEffect"),
    setEffectParam: record("setEffectParam"),
    listPresets: () => [],
    cancelGesture: () => null,
  });
});

afterEach(() => {
  act(() => clearSelection());
  useProjectStore.setState({ state: null });
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("HSL (F3.25)", () => {
  it("shows the sliders of the chosen colour and marks changed colours", async () => {
    show([adjust({ hslGreenSat: { value: 0.4 } })], "hsl");
    expect(screen.getByTestId("inspector-adjust-hslRedHue")).toBeTruthy();
    expect(screen.queryByTestId("inspector-adjust-hslGreenSat")).toBeNull();

    const green = screen.getByTestId("inspector-adjust-hsl-Green");
    expect(green.getAttribute("aria-label")).toBe("Greens (changed)");
    fireEvent.click(green);
    const field = screen.getByTestId<HTMLInputElement>("inspector-adjust-hslGreenSat");
    expect(field.value).toBe("40");
    fireEvent.change(field, { target: { value: "-25" } });
    fireEvent.blur(field);
    await settle();
    expect(sent("setEffectParam")).toEqual([
      {
        refs: [{ clip: "video", effect: "a1" }],
        param: "hslGreenSat",
        value: -0.25,
        at: 0,
        phase: "commit",
      },
    ]);
  });
});

describe("curves (F3.26)", () => {
  it("drags a point of the neutral curve as one gesture", async () => {
    show([adjust()], "curves");
    fireEvent.pointerDown(point(0), { button: 0, pointerId: 1, clientX: 0, clientY: 200 });
    fireEvent.pointerMove(point(0), { pointerId: 1, clientX: 20, clientY: 160 });
    await settle();
    fireEvent.pointerUp(point(0), { pointerId: 1, clientX: 40, clientY: 180 });
    await settle();
    expect(sent("setEffectParam")).toEqual([
      setCurve(
        "curveMaster",
        [
          { x: 0.1, y: 0.2 },
          { x: 1, y: 1 },
        ],
        "update",
      ),
      setCurve("curveMaster", [
        { x: 0.2, y: 0.1 },
        { x: 1, y: 1 },
      ]),
    ]);
  });

  it("adds, removes and resets", async () => {
    const [start, middle, end] = [
      { x: 0, y: 0 },
      { x: 0.5, y: 0.7 },
      { x: 1, y: 1 },
    ];
    show([adjust({ curveMaster: { value: [start, middle, end] } })], "curves");
    expect(screen.getByTestId("inspector-adjust-curve-curveMaster").dataset.set).toBe("true");
    expect(screen.getByTestId("inspector-adjust-curve-curveHueSat").dataset.set).toBe("false");

    fireEvent.doubleClick(screen.getByTestId("adjust-curve-editor"), { clientX: 50, clientY: 100 });
    await settle();
    fireEvent.keyDown(point(1), { key: "Delete" });
    await settle();
    fireEvent.click(screen.getByTestId("inspector-adjust-curve-reset"));
    await settle();
    expect(sent("setEffectParam")).toEqual([
      setCurve("curveMaster", [start, { x: 0.25, y: 0.5 }, middle, end]),
      // Back to the diagonal: stored as the neutral curve.
      setCurve("curveMaster", []),
      setCurve("curveMaster", []),
    ]);
  });

  it("switches curves without changing the clip", async () => {
    show([], "curves");
    const button = screen.getByTestId("inspector-adjust-curve-curveHueSat");
    fireEvent.pointerDown(button);
    fireEvent.click(button);
    await settle();
    expect(calls).toEqual([]);
    // One point per main colour, in the middle.
    expect(screen.getAllByRole("slider", { name: /^Point/ })).toHaveLength(6);
    expect(point(0).getAttribute("aria-valuenow")).toBe("0");
    act(() => point(2).focus());
    expect(screen.getByTestId("adjust-curve-readout").textContent).toBe("120° → 0");
  });

  it("puts the first curve on a clip without adjust with one command", async () => {
    show([], "curves");
    fireEvent.keyDown(point(1), { key: "ArrowDown" });
    await settle();
    expect(sent("addEffect")).toEqual([
      {
        clips: ["video"],
        effect: "adjust",
        settings: {
          params: {
            curveMaster: [
              { x: 0, y: 0 },
              { x: 1, y: 0.98 },
            ],
          },
        },
        index: null,
      },
    ]);
  });
});
