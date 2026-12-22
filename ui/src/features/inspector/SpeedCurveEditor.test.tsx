import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type CurvePoint, mockCommands, SPEED_CURVE_PRESETS } from "@/bindings";
import { t } from "@/i18n";
import { playheadStore, setPlayhead } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { clearSelection, setSelection } from "@/stores/selectionStore";

import { Inspector } from "./Inspector";
import { clip, projectState, S, track } from "./testProject";

let calls: [string, unknown][];
const curve: CurvePoint[] = [
  { x: 0, speed: 100 },
  { x: 5000, speed: 300 },
  { x: 10_000, speed: 100 },
];
const withCurve = (points = curve) => ({
  // 4 s of source in 2 s.
  sourceEnd: 4 * S,
  speedCurve: { points, map: [] },
});
const custom = (points: CurvePoint[], phase = "commit", clips = ["curved"]) => [
  "setSpeedCurve",
  { clips, curve: { kind: "custom", points }, phase },
];

let revision = 0;
/** The project as Rust would push it: `points` and `duration` of the curved clip. */
function push(points = curve, duration = 2 * S, locked = false) {
  revision += 1;
  const clips = [
    clip("curved", { ...withCurve(points), duration }),
    clip("plain", { start: 10 * S }),
    clip("image", {
      start: 20 * S,
      audio: null,
      source: { kind: "media", media: "img", sourceIn: 0, speed: 100, reverse: false },
    }),
  ];
  act(() =>
    useProjectStore.setState({ state: projectState([track("main", "video", clips, locked)], revision) }),
  );
}
function show(selected: string[], locked = false) {
  push(curve, 2 * S, locked);
  act(() => setSelection(selected));
  render(<Inspector />);
}

const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 40)));
const point = (index: number) => screen.getByTestId(`speed-curve-point-${index}`);
/** Radix tabs activate on mousedown. */
const openTab = (tab: "constant" | "curve") =>
  fireEvent.mouseDown(screen.getByTestId(`speed-tab-${tab}`), { button: 0 });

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
  // The graph is 200 × 100 px at (0, 0).
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 200, 100));
  mockCommands({
    setSpeedCurve: (args) => (calls.push(["setSpeedCurve", args]), null),
    setClipSpeed: (args) => (calls.push(["setClipSpeed", args]), null),
    cancelGesture: () => (calls.push(["cancelGesture", {}]), null),
  });
});

afterEach(() => {
  act(() => clearSelection());
  useProjectStore.setState({ state: null });
  setPlayhead(0);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("Speed tabs (F2.95)", () => {
  it("opens the curve tab without an edit, and starts from the constant speed", async () => {
    show(["plain"]);
    expect(screen.queryByTestId("speed-curve-editor")).toBeNull();
    openTab("curve");
    expect(point(0).getAttribute("aria-valuenow")).toBe("100");
    expect(point(1).getAttribute("aria-valuenow")).toBe("100");
    openTab("constant");
    await settle();
    expect(calls).toEqual([]);
  });

  it("goes back to constant at the average speed, keeping the length", async () => {
    show(["curved"]);
    expect(screen.getByTestId("speed-curve-editor")).toBeTruthy();
    openTab("constant");
    await settle();
    expect(calls).toEqual([["setClipSpeed", { clips: ["curved"], speed: 200, phase: "commit" }]]);
  });

  it("applies a preset as one commit and marks the one in use", async () => {
    show(["curved"]);
    fireEvent.click(screen.getByTestId("speed-curve-preset-hero"));
    await settle();
    expect(calls).toEqual([
      ["setSpeedCurve", { clips: ["curved"], curve: { kind: "preset", preset: "hero" }, phase: "commit" }],
    ]);
    push([...(SPEED_CURVE_PRESETS.find((p) => p.preset === "hero")?.points ?? [])]);
    expect(screen.getByTestId("speed-curve-preset-hero").getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("speed-curve-preset-bullet").getAttribute("aria-pressed")).toBe("false");
  });

  it("edits every selected clip and says when they differ", async () => {
    show(["curved", "plain"]);
    expect(screen.getByTestId("speed-curve-mixed").textContent).toBe(t.inspector.speed.curve.mixed);
    fireEvent.keyDown(point(1), { key: "Delete" });
    await settle();
    expect(calls).toEqual([
      custom(
        [
          { x: 0, speed: 100 },
          { x: 10_000, speed: 100 },
        ],
        "commit",
        ["curved", "plain"],
      ),
    ]);
  });

  it("does not show for images", () => {
    show(["image"]);
    expect(screen.queryByTestId("speed-tab-curve")).toBeNull();
  });
});

describe("Speed curve editor", () => {
  it("drags a point as one gesture, unmoved by the clip getting longer", async () => {
    show(["curved"]);
    fireEvent.pointerDown(point(1), { button: 0, pointerId: 1, clientX: 102, clientY: 30 });
    fireEvent.pointerMove(point(1), { pointerId: 1, clientX: 122, clientY: 30 });
    await settle();
    const moved = [curve[0], { x: 6000, speed: 300 }, curve[2]] as CurvePoint[];
    expect(calls).toEqual([custom(moved, "update")]);
    // Rust answers with a clip twice as long.
    push(moved, 4 * S);
    expect(point(1).style.left).toBe("60%");
    expect(screen.getByTestId("speed-curve-readout").textContent).toBe("3×");
    fireEvent.pointerMove(point(1), { pointerId: 1, clientX: 132, clientY: 30 });
    fireEvent.pointerUp(point(1), { pointerId: 1, clientX: 132, clientY: 30 });
    await settle();
    expect(calls.at(-1)).toEqual(custom([curve[0], { x: 6500, speed: 300 }, curve[2]] as CurvePoint[]));
    expect(calls.filter(([, args]) => (args as { phase: string }).phase === "commit")).toHaveLength(1);
  });

  it("moves an end point only up and down, and cancels on Escape", async () => {
    show(["curved"]);
    fireEvent.pointerDown(point(0), { button: 0, pointerId: 1, clientX: 0, clientY: 50 });
    fireEvent.pointerMove(point(0), { pointerId: 1, clientX: 80, clientY: 0 });
    await settle();
    expect(calls).toEqual([custom([{ x: 0, speed: 1000 }, curve[1], curve[2]] as CurvePoint[], "update")]);
    fireEvent.keyDown(window, { key: "Escape" });
    fireEvent.pointerUp(point(0), { pointerId: 1, clientX: 80, clientY: 0 });
    await settle();
    expect(calls.slice(1)).toEqual([["cancelGesture", {}]]);
  });

  it("adds a point on a double-click and removes one on a double-click or Delete", async () => {
    show(["curved"]);
    // A press without a move sends nothing.
    fireEvent.pointerDown(point(1), { button: 0, pointerId: 1, clientX: 100, clientY: 30 });
    fireEvent.pointerUp(point(1), { pointerId: 1, clientX: 100, clientY: 30 });
    fireEvent.doubleClick(screen.getByTestId("speed-curve-editor"), { clientX: 50, clientY: 50 });
    fireEvent.doubleClick(point(1));
    fireEvent.keyDown(point(1), { key: "Delete" });
    await settle();
    const without = [curve[0], curve[2]] as CurvePoint[];
    expect(calls).toEqual([
      custom([curve[0], { x: 2500, speed: 100 }, curve[1], curve[2]] as CurvePoint[]),
      custom(without),
      custom(without),
    ]);
  });

  it("keeps Delete on an end point away from the editor, which would delete the clip", async () => {
    show(["curved"]);
    // `fireEvent` returns false when the default was prevented.
    expect(fireEvent.keyDown(point(0), { key: "Delete" })).toBe(false);
    await settle();
    expect(calls).toEqual([]);
  });

  it("nudges a point with the arrow keys and adds one at the playhead", async () => {
    show(["curved"]);
    fireEvent.keyDown(point(1), { key: "ArrowRight" });
    act(() => setPlayhead(S / 2));
    fireEvent.click(screen.getByTestId("speed-curve-add"));
    await settle();
    expect(calls).toEqual([
      custom([curve[0], { x: 5100, speed: 300 }, curve[2]] as CurvePoint[]),
      custom([curve[0], { x: 2500, speed: 200 }, curve[1], curve[2]] as CurvePoint[]),
    ]);
  });

  it("shows the playhead over the clip only", () => {
    show(["curved"]);
    const line = screen.getByTestId("speed-curve-playhead");
    act(() => setPlayhead(S / 2));
    expect([line.hidden, line.style.left]).toEqual([false, "25%"]);
    act(() => playheadStore.setState({ time: 3 * S }));
    expect(line.hidden).toBe(true);
  });

  it("is read-only on a locked track", async () => {
    show(["curved"], true);
    fireEvent.keyDown(point(1), { key: "ArrowUp" });
    fireEvent.doubleClick(point(1));
    fireEvent.doubleClick(screen.getByTestId("speed-curve-editor"), { clientX: 50, clientY: 50 });
    await settle();
    expect(calls).toEqual([]);
  });
});
