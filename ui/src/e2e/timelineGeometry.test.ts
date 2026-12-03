import { afterEach, describe, expect, it, vi } from "vitest";

import { clip, projectState, S, track } from "@/features/inspector/testProject";
import {
  RULER_HEIGHT,
  TIMELINE_CANVAS_TEST_ID,
  timeToX,
  trackAt,
  trackTop,
  xToTime,
} from "@/features/timeline/geometry";
import { hitTest } from "@/features/timeline/hitTest";
import { useProjectStore } from "@/stores/projectStore";
import { setViewport, timelineViewStore } from "@/stores/timelineViewStore";
import { useUiStore } from "@/stores/uiStore";

import {
  createTimelineGeometryHooks,
  layoutClips,
  layoutTimeToX,
  layoutTrack,
  layoutTrackAt,
  layoutXToTime,
  type TimelineLayout,
} from "./timelineGeometry";

const tracks = [
  track("v1", "video", [clip("a", { start: S, duration: 2 * S }), clip("b", { start: 3 * S, duration: S })]),
  track("a1", "audio", [clip("c", { start: 0, duration: 4 * S })]),
  track("t1", "text", [clip("far", { start: 60 * S, duration: S })]),
];

const layout: TimelineLayout = {
  canvas: { x: 240, y: 500, width: 800, height: 300 },
  viewport: { scroll: S / 2, flicksPerPixel: S / 100 },
  trackHeight: 64,
  tracks,
};

/** A client point back in canvas coordinates, as `Timeline.tsx` hands them to `hitTest`. */
const local = (x: number, y: number) => [x - layout.canvas.x, y - layout.canvas.y] as const;

describe("timeline geometry for e2e", () => {
  it("maps time to client x with the timeline's own functions", () => {
    expect(layoutTimeToX(layout, S)).toBe(layout.canvas.x + timeToX(S, layout.viewport));
    expect(layoutTimeToX(layout, S / 2)).toBe(layout.canvas.x);
    expect(layoutXToTime(layout, layout.canvas.x + 150)).toBe(xToTime(150, layout.viewport));
    expect(layoutXToTime(layout, layoutTimeToX(layout, 7 * S))).toBe(7 * S);
  });

  it("puts tracks where the renderer draws their lanes", () => {
    tracks.forEach((t, index) => {
      const box = layoutTrack(layout, index);
      expect(box).toMatchObject({ id: t.id, index, height: layout.trackHeight });
      expect(box?.y).toBe(layout.canvas.y + trackTop(index, layout.trackHeight));
      expect(layoutTrackAt(layout, box?.centerY ?? 0)).toBe(index);
      expect(layoutTrackAt(layout, box?.centerY ?? 0)).toBe(
        trackAt((box?.centerY ?? 0) - layout.canvas.y, tracks.length, layout.trackHeight),
      );
    });
    expect(layoutTrack(layout, tracks.length)).toBeNull();
    expect(layoutTrackAt(layout, layout.canvas.y + RULER_HEIGHT - 1)).toBeNull();
  });

  it("gives each clip a box whose centre hit-tests to that clip's body", () => {
    const boxes = layoutClips(layout);
    expect(boxes.map((box) => box.id)).toEqual(["a", "b", "c", "far"]);
    for (const box of boxes) {
      const hit = hitTest(...local(box.centerX, box.centerY), tracks, layout.viewport, layout.trackHeight);
      expect(hit).toMatchObject({ kind: "clip", track: box.trackIndex, clip: { id: box.id }, zone: "body" });
      // Just inside the left and right edges are the trim zones.
      expect(
        hitTest(...local(box.x + 1, box.centerY), tracks, layout.viewport, layout.trackHeight),
      ).toMatchObject({ clip: { id: box.id }, zone: "start" });
      expect(
        hitTest(...local(box.x + box.width - 1, box.centerY), tracks, layout.viewport, layout.trackHeight),
      ).toMatchObject({ clip: { id: box.id }, zone: "end" });
    }
  });

  it("measures clips in client px and marks the ones scrolled out of view", () => {
    const [a, , , far] = layoutClips(layout);
    expect(a).toMatchObject({ x: 240 + 50, width: 200, y: 500 + RULER_HEIGHT, height: 64, visible: true });
    expect(far).toMatchObject({ track: "t1", trackIndex: 2, visible: false });
  });
});

describe("createTimelineGeometryHooks", () => {
  afterEach(() => {
    document.body.innerHTML = "";
    useProjectStore.setState({ state: null });
    setViewport({ scroll: 0, flicksPerPixel: S / 80 });
  });

  it("returns nothing while no timeline is mounted", () => {
    const hooks = createTimelineGeometryHooks();
    expect(hooks.canvas()).toBeNull();
    expect(hooks.timeToX(S)).toBeNull();
    expect(hooks.clips()).toEqual([]);
    expect(hooks.clip("a")).toBeNull();
  });

  it("reads the mounted canvas and the live stores", () => {
    const canvas = document.createElement("canvas");
    canvas.dataset.testid = TIMELINE_CANVAS_TEST_ID;
    vi.spyOn(canvas, "getBoundingClientRect").mockReturnValue(
      DOMRect.fromRect({ x: 240, y: 500, width: 800, height: 300 }),
    );
    document.body.append(canvas);
    useProjectStore.getState().apply(projectState(tracks));
    useUiStore.setState({ trackHeight: 64 });
    setViewport(layout.viewport);

    const hooks = createTimelineGeometryHooks();
    expect(hooks.canvas()).toEqual(layout.canvas);
    expect(hooks.viewport()).toEqual({ ...timelineViewStore.getState().viewport, trackHeight: 64 });
    expect(hooks.clips()).toEqual(layoutClips(layout));
    expect(hooks.clip("b")).toEqual(layoutClips(layout)[1]);
    expect(hooks.timeToX(S)).toBe(layoutTimeToX(layout, S));
    expect(hooks.xToTime(400)).toBe(layoutXToTime(layout, 400));
    expect(hooks.track(1)).toEqual(layoutTrack(layout, 1));
    expect(hooks.trackAtY(layoutTrack(layout, 2)?.centerY ?? 0)).toBe(2);
  });
});
