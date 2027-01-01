/** What the timeline does not do again: React renders on edits, draws during playback (F3.49). */
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Profiler } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { TooltipProvider } from "@/components/ui/tooltip";
import { track } from "@/features/inspector/testProject";
import { t } from "@/i18n";
import { FLICKS_PER_SECOND as S } from "@/lib/time";
import { playheadStore } from "@/stores/playheadStore";
import { type ProjectState, useProjectStore } from "@/stores/projectStore";
import { applyRenderCache, initialRenderCacheState, renderCacheStore } from "@/stores/renderCacheStore";
import { setSelection } from "@/stores/selectionStore";
import { setViewport } from "@/stores/timelineViewStore";

import { trackTop } from "./geometry";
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
  // The canvas is cleared once per draw.
  return log.filter((line) => line === "clearRect(0,0,1500,400)").length;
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
  renderCacheStore.setState(initialRenderCacheState);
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

describe("the render cache strip", () => {
  const view = (state: "needed" | "ready") => ({
    projectRevision: 1,
    ranges: [{ start: S, end: 2 * S, state }],
  });
  /** 80 px per second: the range is at x 80 to 160, in the last 3 of the ruler's 28 px. */
  const strip = () => log.filter((line) => line === "fillRect(80,25,80,3)").length;

  it("redraws when a part changes, without rendering React", () => {
    mount(longProject(500));
    act(() => applyRenderCache(view("needed")));
    expect(frame()).toBe(1);
    expect(strip()).toBe(1);
    act(() => applyRenderCache(view("ready")));
    expect(frame()).toBe(1);
    expect(onRender).not.toHaveBeenCalled();
  });

  it("says in words what the part under the pointer is, on the ruler only", () => {
    mount(longProject(500));
    act(() => applyRenderCache(view("ready")));
    const canvas = screen.getByTestId("timeline-canvas");
    canvas.hasPointerCapture = () => false; // jsdom has no pointer capture
    const move = (clientX: number, clientY: number, buttons = 0) => {
      fireEvent(canvas, new MouseEvent("pointermove", { bubbles: true, clientX, clientY, buttons }));
      return canvas.title;
    };
    expect(move(100, 10)).toBe(t.timeline.renderCache.ready);
    expect(move(200, 10)).toBe("");
    expect(move(100, 10)).not.toBe("");
    expect(move(100, 60)).toBe("");
    expect(move(100, 10, 1)).toBe("");
    act(() => useProjectStore.getState().apply({ ...longProject(500, 2), dirty: true }));
    expect(move(100, 10)).toBe(t.timeline.renderCache.stale(t.timeline.renderCache.ready));
    expect(onRender).not.toHaveBeenCalled();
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

  /** How often the playhead's own canvas was drawn in the last frame. */
  const playheadDraws = () => log.filter((line) => line === "clearRect(0,0,160,400)").length;

  it("draws the playhead every frame and the lanes never, without rendering React", () => {
    mount(longProject(500));
    act(() => setViewport(VIEWS.wholeProject));
    play();
    frame();
    onRender.mockClear();
    for (let i = 0; i < 30; i++) {
      expect(step()).toBe(0);
      expect(playheadDraws()).toBe(1);
    }
    expect(onRender).not.toHaveBeenCalled();
    // Anything else that changes is still drawn at once.
    act(() => setSelection(["main-3"]));
    expect(step()).toBe(1);
    expect(step()).toBe(0);
  });

  it("settles after a pause and then asks for no more frames", () => {
    mount(longProject(500));
    play();
    for (let i = 0; i < 60; i++) step();
    act(() => playheadStore.setState({ state: "paused", rate: 0 }));
    let settling = 0;
    while (frames.size > 0 && settling < 200) {
      now += 1000 / 60;
      frame();
      settling++;
    }
    expect(settling).toBeGreaterThan(10);
    expect(settling).toBeLessThan(60);
  });
});
