/** What the timeline does not do again: React renders on edits, draws during playback (F3.49). */
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, render, screen } from "@testing-library/react";
import { Profiler } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { TooltipProvider } from "@/components/ui/tooltip";
import { track } from "@/features/inspector/testProject";
import { FLICKS_PER_SECOND as S } from "@/lib/time";
import { playheadStore } from "@/stores/playheadStore";
import { type ProjectState, useProjectStore } from "@/stores/projectStore";
import { setSelection } from "@/stores/selectionStore";
import { setViewport } from "@/stores/timelineViewStore";

import { DEFAULT_VIEWPORT, trackTop } from "./geometry";
import { longProject, recordingContext, VIEWS } from "./testLongTimeline";
import { Timeline } from "./Timeline";

const onRender = vi.fn();
let log: string[];
let frames: Map<number, FrameRequestCallback>;
let lastFrame = 0;
let now: number;

/** Runs the animation frame that was asked for; how many times the canvas was drawn in it. */
function frame(): number {
  const due = frames;
  frames = new Map();
  log.length = 0;
  act(() => due.forEach((callback) => callback(now)));
  // The background is filled once per draw.
  return log.filter((line) => line === "fillRect(0,0,1500,400)").length;
}

const apply = (state: ProjectState) => act(() => useProjectStore.getState().apply(state));

/** The project as the next `project-changed` brings it: equal content, all new objects. */
const received = (state: ProjectState, revision: number): ProjectState => ({
  ...structuredClone(state),
  revision,
});

function mount(state: ProjectState) {
  useProjectStore.setState({ state });
  render(
    <TooltipProvider>
      <Profiler id="timeline" onRender={onRender}>
        <Timeline />
      </Profiler>
    </TooltipProvider>,
  );
  frame();
  onRender.mockClear();
}

beforeEach(() => {
  mockWindows("main");
  mockIPC(() => 0);
  log = [];
  frames = new Map();
  now = 1000;
  vi.spyOn(performance, "now").mockImplementation(() => now);
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
    frames.set(++lastFrame, callback);
    return lastFrame;
  });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => frames.delete(id));
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(private readonly callback: (entries: { contentRect: object }[]) => void) {}
      observe() {
        this.callback([{ contentRect: { width: 1500, height: 400 } }]);
      }
      unobserve() {}
      disconnect() {}
    },
  );
  const context = recordingContext(log);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation((() => context) as never);
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  setSelection([]);
  playheadStore.setState({ time: 0, at: 0, state: "paused", rate: 0 });
  useProjectStore.setState({ state: null });
});

describe("an edit of a clip", () => {
  it("redraws the canvas and renders no React component", () => {
    const state = longProject(500);
    mount(state);
    const next = received(state, 2);
    const moved = next.project.tracks[0]?.clips[0];
    if (moved) moved.name = "Moved";
    apply(next);
    expect(frame()).toBe(1);
    expect(onRender).not.toHaveBeenCalled();
  });

  it("does so with clips selected", () => {
    const state = longProject(500);
    setSelection(["main-3", "main-4"]);
    mount(state);
    apply(received(state, 2));
    expect(frame()).toBe(1);
    expect(onRender).not.toHaveBeenCalled();
  });
});

describe("a change of a track", () => {
  it("shows in its header", () => {
    const state = longProject(500);
    mount(state);
    const next = received(state, 2);
    const first = next.project.tracks[0];
    if (first) first.name = "Lower thirds";
    apply(next);
    expect(screen.getByText("Lower thirds")).toBeInTheDocument();
  });

  it("makes room for a new track", () => {
    const state = longProject(500);
    mount(state);
    const next = received(state, 2);
    next.project.tracks.push({ ...track("new", "audio", []), name: "Voice" });
    apply(next);
    expect(screen.getByText("Voice")).toBeInTheDocument();
    const canvas = screen.getByTestId("timeline-canvas");
    expect(canvas.parentElement?.style.minHeight).toBe(`${trackTop(5) + 2}px`);
  });
});

describe("playback", () => {
  const play = () => act(() => playheadStore.setState({ time: 10 * S, at: now, state: "playing", rate: 1 }));
  /** One frame later: the engine's tick and the animation frame. */
  const step = () => {
    now += 1000 / 60;
    act(() => playheadStore.setState((s) => ({ time: s.time + S / 60, at: now })));
    return frame();
  };

  it("draws every frame zoomed in, without rendering React", () => {
    mount(longProject(500));
    act(() => setViewport({ ...DEFAULT_VIEWPORT }));
    play();
    frame();
    onRender.mockClear();
    expect(Array.from({ length: 30 }, step).reduce((a, b) => a + b, 0)).toBe(30);
    expect(onRender).not.toHaveBeenCalled();
  });

  it("draws the whole hour only when the playhead reaches another pixel", () => {
    mount(longProject(500));
    act(() => setViewport(VIEWS.wholeProject));
    play();
    frame();
    // 2.4 s per pixel: 10 s of playback cross 4 or 5 of them.
    const draws = Array.from({ length: 600 }, step).reduce((a, b) => a + b, 0);
    expect(draws).toBeGreaterThanOrEqual(4);
    expect(draws).toBeLessThanOrEqual(5);
    // Anything else that changes is still drawn at once.
    act(() => setSelection(["main-3"]));
    expect(step()).toBe(1);
    expect(step()).toBe(0);
  });
});
