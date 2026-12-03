/**
 * Read-only timeline geometry for e2e specs (`window.__cutframeE2E.timeline`, design
 * `e2e-testing.md` §4): the timeline is a canvas, so specs need coordinates to click and drag.
 * Everything is derived from `features/timeline/geometry.ts`, the same functions the renderer and
 * hit-testing use, and returned in client (viewport) CSS px, the coordinates Playwright's mouse
 * takes. A clip's box is its whole lane height, the area `hitTest` gives to the clip.
 */
import type { ClipId, TrackId, TrackView } from "@/bindings";
import {
  TIMELINE_CANVAS_TEST_ID,
  timeToX,
  trackAt,
  trackTop,
  type Viewport,
  xToTime,
} from "@/features/timeline/geometry";
import { useProjectStore } from "@/stores/projectStore";
import { timelineViewStore } from "@/stores/timelineViewStore";
import { useUiStore } from "@/stores/uiStore";

export type Box = { x: number; y: number; width: number; height: number };

export type TrackBox = Box & { id: TrackId; index: number; centerY: number };

export type ClipBox = Box & {
  id: ClipId;
  track: TrackId;
  trackIndex: number;
  start: number;
  duration: number;
  centerX: number;
  centerY: number;
  /** Whether any of it is inside the canvas (scrolled into view). */
  visible: boolean;
};

/** What the geometry is computed from: the canvas's client box and the timeline state. */
export type TimelineLayout = {
  canvas: Box;
  viewport: Viewport;
  trackHeight: number;
  tracks: readonly Pick<TrackView, "id" | "clips">[];
};

/** Client x of `time` (flicks). */
export function layoutTimeToX(layout: TimelineLayout, time: number): number {
  return layout.canvas.x + timeToX(time, layout.viewport);
}

/** Time (whole flicks) under client x. */
export function layoutXToTime(layout: TimelineLayout, x: number): number {
  return xToTime(x - layout.canvas.x, layout.viewport);
}

/** The lane of track `index` in client px; `null` past the last track. */
export function layoutTrack(layout: TimelineLayout, index: number): TrackBox | null {
  const track = layout.tracks[index];
  if (!track || index < 0) return null;
  const y = layout.canvas.y + trackTop(index, layout.trackHeight);
  return {
    id: track.id,
    index,
    x: layout.canvas.x,
    y,
    width: layout.canvas.width,
    height: layout.trackHeight,
    centerY: y + layout.trackHeight / 2,
  };
}

/** Index of the track under client y, `null` for the ruler, gaps and empty space. */
export function layoutTrackAt(layout: TimelineLayout, y: number): number | null {
  return trackAt(y - layout.canvas.y, layout.tracks.length, layout.trackHeight);
}

/** Every clip's box in client px, track by track in model order. */
export function layoutClips(layout: TimelineLayout): ClipBox[] {
  const { canvas, viewport, trackHeight } = layout;
  return layout.tracks.flatMap((track, trackIndex) => {
    const y = canvas.y + trackTop(trackIndex, trackHeight);
    return track.clips.map((clip) => {
      const x = layoutTimeToX(layout, clip.start);
      const width = clip.duration / viewport.flicksPerPixel;
      return {
        id: clip.id,
        track: track.id,
        trackIndex,
        start: clip.start,
        duration: clip.duration,
        x,
        y,
        width,
        height: trackHeight,
        centerX: x + width / 2,
        centerY: y + trackHeight / 2,
        visible: x < canvas.x + canvas.width && x + width > canvas.x,
      };
    });
  });
}

/** The live layout: `null` while no timeline canvas is mounted (home screen). */
export function readTimelineLayout(root: ParentNode = document): TimelineLayout | null {
  const canvas = root.querySelector(`[data-testid="${TIMELINE_CANVAS_TEST_ID}"]`);
  if (!canvas) return null;
  const rect = canvas.getBoundingClientRect();
  return {
    canvas: { x: rect.left, y: rect.top, width: rect.width, height: rect.height },
    viewport: timelineViewStore.getState().viewport,
    trackHeight: useUiStore.getState().trackHeight,
    tracks: useProjectStore.getState().state?.project.tracks ?? [],
  };
}

/** `window.__cutframeE2E.timeline`: every call reads the current layout; `null` when unmounted. */
export type TimelineGeometryHooks = {
  /** The canvas's client box. */
  canvas(): Box | null;
  /** Scroll (flicks at the left edge) and zoom (flicks per CSS px), plus the lane height in px. */
  viewport(): { scroll: number; flicksPerPixel: number; trackHeight: number } | null;
  timeToX(time: number): number | null;
  xToTime(x: number): number | null;
  track(index: number): TrackBox | null;
  trackAtY(y: number): number | null;
  clips(): ClipBox[];
  clip(id: ClipId): ClipBox | null;
};

export function createTimelineGeometryHooks(root: ParentNode = document): TimelineGeometryHooks {
  const read = () => readTimelineLayout(root);
  return {
    canvas: () => read()?.canvas ?? null,
    viewport: () => {
      const layout = read();
      return layout && { ...layout.viewport, trackHeight: layout.trackHeight };
    },
    timeToX: (time) => {
      const layout = read();
      return layout && layoutTimeToX(layout, time);
    },
    xToTime: (x) => {
      const layout = read();
      return layout && layoutXToTime(layout, x);
    },
    track: (index) => {
      const layout = read();
      return layout && layoutTrack(layout, index);
    },
    trackAtY: (y) => {
      const layout = read();
      return layout && layoutTrackAt(layout, y);
    },
    clips: () => {
      const layout = read();
      return layout ? layoutClips(layout) : [];
    },
    clip: (id) => {
      const layout = read();
      return (layout && layoutClips(layout).find((clip) => clip.id === id)) ?? null;
    },
  };
}
