import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type EffectInstanceView_Serialize, mockCommands } from "@/bindings";
import { eyedropperStore } from "@/features/compositing/eyedropper";
import { useLibraryStore } from "@/features/library/libraryStore";
import { t } from "@/i18n";
import { setPlayhead } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { clearSelection, setSelection } from "@/stores/selectionStore";

import { Inspector } from "./Inspector";
import { clip, projectState, track, visual } from "./testProject";

let calls: [string, unknown][];

function instance(
  id: string,
  effect: string,
  params: Record<string, unknown> = {},
): EffectInstanceView_Serialize {
  return {
    id,
    effect: { id: effect, version: 1 },
    enabled: true,
    mix: { value: 1 },
    params: Object.fromEntries(Object.entries(params).map(([key, value]) => [key, { value }])),
    lut: null,
    missing: false,
  } as EffectInstanceView_Serialize;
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
  useLibraryStore.setState({ effects: [], status: "ready" });
  const record = (name: string) => (args: unknown) => (calls.push([name, args]), null);
  mockCommands({
    addEffect: record("addEffect"),
    removeEffects: record("removeEffects"),
    setEffectParam: record("setEffectParam"),
    resetEffect: record("resetEffect"),
    setClipProperty: record("setClipProperty"),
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
  eyedropperStore.setState({ clips: null });
  vi.unstubAllGlobals();
});

describe("Blend mode (F2.63)", () => {
  it("sets the blend mode of the selected clips in one commit", async () => {
    show();
    fireEvent.change(screen.getByTestId("inspector-blend"), { target: { value: "screen" } });
    await settle();
    expect(sent("setClipProperty")).toEqual([
      { clips: ["video"], value: { property: "blend", value: "screen" }, at: null, phase: "commit" },
    ]);
  });
});

describe("Mask (F2.64, F2.65)", () => {
  it("adds a mask of the chosen shape; sliders show once it exists", async () => {
    show();
    expect(screen.queryByTestId("inspector-mask-width")).toBeNull();
    fireEvent.click(screen.getByTestId("inspector-mask-heart"));
    await settle();
    expect(sent("addEffect")).toEqual([
      { clips: ["video"], effect: "mask", settings: { params: { shape: "heart" } }, index: null },
    ]);
  });

  it("changes the shape, inverts and removes an existing mask", async () => {
    show([instance("m1", "mask", { shape: "rectangle" })]);
    expect(screen.getByTestId("inspector-mask-rectangle").getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("inspector-mask-roundness")).toBeTruthy();
    fireEvent.click(screen.getByTestId("inspector-mask-star"));
    fireEvent.click(screen.getByLabelText(t.inspector.mask.invert));
    fireEvent.click(screen.getByTestId("inspector-mask-none"));
    await settle();
    const ref = [{ clip: "video", effect: "m1" }];
    expect(sent("setEffectParam")).toEqual([
      { refs: ref, param: "shape", value: "star", at: 0, phase: "commit" },
      { refs: ref, param: "invert", value: true, at: 0, phase: "commit" },
    ]);
    expect(sent("removeEffects")).toEqual([{ refs: ref }]);
  });

  it("shows only the sliders of a linear mask", () => {
    show([instance("m1", "mask", { shape: "linear" })]);
    expect(screen.queryByTestId("inspector-mask-width")).toBeNull();
    expect(screen.getByTestId("inspector-mask-rotation")).toBeTruthy();
    expect(screen.getByTestId("inspector-mask-feather")).toBeTruthy();
  });
});

describe("Chroma key (F2.66)", () => {
  it("turns on as the first effect of the clip", async () => {
    show([instance("a1", "adjust")]);
    fireEvent.click(screen.getByLabelText(t.inspector.chromaKey.enable));
    await settle();
    expect(sent("addEffect")).toEqual([{ clips: ["video"], effect: "chroma-key", settings: null, index: 0 }]);
  });

  it("shows the key colour and arms the preview picker for the selection", () => {
    show([instance("k1", "chroma-key", { key: "#0000ffff" })]);
    expect(screen.getByTestId<HTMLInputElement>("inspector-chroma-color").value.toLowerCase()).toContain(
      "0000ff",
    );
    fireEvent.click(screen.getByTestId("inspector-chroma-pick"));
    expect(eyedropperStore.getState().clips).toEqual(["video"]);
    fireEvent.click(screen.getByTestId("inspector-chroma-pick"));
    expect(eyedropperStore.getState().clips).toBeNull();
  });
});
