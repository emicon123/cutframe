import { createStore } from "zustand/vanilla";

import { DEFAULT_VIEWPORT, type Viewport, zoomToFit } from "@/features/timeline/geometry";
import { timelineKey } from "@/stores/openTimeline";
import { useProjectStore } from "@/stores/projectStore";

/** The timeline's in/out range (F2.97). `null` on an end that is not set. */
export type TimelineRange = { in: number | null; out: number | null };

export const EMPTY_RANGE: TimelineRange = { in: null, out: null };

/**
 * The timeline's scroll and zoom, the width of its lanes and its in/out range. A vanilla store
 * like `playheadStore`: the canvas reads and subscribes to it directly, so scrolling and zooming
 * never re-render React; only the zoom slider subscribes to `flicksPerPixel`. UI state, not the
 * model.
 */
export const timelineViewStore = createStore<{
  viewport: Viewport;
  width: number;
  range: TimelineRange;
  /**
   * When the user last scrolled with the horizontal scrollbar (`performance.now()`), or
   * `Infinity` while its thumb is held: playback's follow (F1.31) holds off meanwhile.
   */
  manualScrollAt: number;
}>()(() => ({
  viewport: DEFAULT_VIEWPORT,
  width: 0,
  range: EMPTY_RANGE,
  manualScrollAt: -Infinity,
}));

export function setViewport(viewport: Viewport) {
  timelineViewStore.setState({ viewport });
}

/** A scroll by the user from the scrollbar: moves the view and holds playback's follow off. */
export function scrollManually(viewport: Viewport, now: number) {
  timelineViewStore.setState({ viewport, manualScrollAt: now });
}

/** The scrollbar's thumb is held (`true`) or released (`false`) at `now`. */
export function holdManualScroll(held: boolean, now: number) {
  timelineViewStore.setState({ manualScrollAt: held ? Infinity : now });
}

export function setLaneWidth(width: number) {
  timelineViewStore.setState({ width });
}

/** Sets the in point (`I`) or the out point (`O`); keeps the other end. */
export function setRangeEnd(edge: "in" | "out", time: number) {
  const range = timelineViewStore.getState().range;
  const next = edge === "in" ? { ...range, in: time } : { ...range, out: time };
  // An in point after the out point (or the reverse) drops the other end, so the range stays valid.
  if (edge === "in" && next.out !== null && time >= next.out) next.out = null;
  if (edge === "out" && next.in !== null && time <= next.in) next.in = null;
  timelineViewStore.setState({ range: next });
}

/** Sets both ends at once. */
export function setRange(range: TimelineRange) {
  timelineViewStore.setState({ range });
}

export function clearRange() {
  timelineViewStore.setState({ range: EMPTY_RANGE });
}

/** Scroll, zoom and in/out range of the timelines of this project that are not open now. */
const left = new Map<string, { viewport: Viewport; range: TimelineRange }>();

// Each timeline (the main one, the inside of each compound clip) keeps its own scroll, zoom and
// range, whatever opened another one: the breadcrumb, a double-click, undo. One opened for the first
// time shows all of itself. The range is in the times of its timeline, so it never crosses over.
useProjectStore.subscribe((s, previous) => {
  if (s.state === previous.state || !previous.state || !s.state) return;
  if (s.state.project.id !== previous.state.project.id) {
    left.clear();
    timelineViewStore.setState({ viewport: DEFAULT_VIEWPORT, range: EMPTY_RANGE });
    return;
  }
  const from = timelineKey(previous.state);
  const to = timelineKey(s.state);
  if (from === to) return;
  const { viewport, range, width } = timelineViewStore.getState();
  left.set(from, { viewport, range });
  timelineViewStore.setState(
    left.get(to) ?? { viewport: zoomToFit(s.state.project.duration, width), range: EMPTY_RANGE },
  );
});
