import { describe, expect, it } from "vitest";

import { FLICKS_PER_SECOND } from "@/lib/time";

import { TRACK_HEIGHT, trackTop } from "./geometry";
import {
  applyToAllClips,
  blockSpan,
  cutAtEdge,
  cutDropTarget,
  cutsOf,
  edgeDragDuration,
  locateCut,
  MIN_BLOCK_PIXELS,
  missingBands,
  transitionHit,
  type TransitionTrack,
  transitionWindow,
} from "./transitions";

const S = FLICKS_PER_SECOND;
// 1 px = 1/100 s.
const viewport = { scroll: 0, flicksPerPixel: S / 100 };
const frame = S / 100;
const fade = (duration: number) => ({ duration, missing: false, effect: { id: "cross-dissolve" } });

const video: TransitionTrack = {
  id: "v",
  kind: "video",
  locked: false,
  // Out of order on purpose; a gap between b and c; a touches b, c touches d.
  clips: [
    { id: "b", start: S, duration: S },
    { id: "a", start: 0, duration: S, transition: fade(S / 2) },
    { id: "c", start: 3 * S, duration: S },
    { id: "d", start: 4 * S, duration: S, transition: null },
  ],
};
const audio: TransitionTrack = {
  id: "a1",
  kind: "audio",
  locked: false,
  clips: [
    { id: "x", start: 0, duration: S },
    { id: "y", start: S, duration: S },
  ],
};
const tracks = [video, audio];
const low = (index: number) => trackTop(index) + TRACK_HEIGHT - 10;

describe("cuts", () => {
  it("lists touching clips of video tracks in time order", () => {
    expect(cutsOf(video, 0).map((cut) => [cut.left.id, cut.right.id, cut.time / S])).toEqual([
      ["a", "b", 1],
      ["c", "d", 4],
    ]);
    expect(cutsOf(audio, 1)).toEqual([]);
  });

  it("finds the cut after a clip", () => {
    expect(locateCut(tracks, "a")?.right.id).toBe("b");
    expect(locateCut(tracks, "b")).toBeNull();
    expect(locateCut(tracks, "d")).toBeNull();
    expect(locateCut(tracks, "x")).toBeNull();
  });

  it("finds the cut at a clip edge", () => {
    expect(cutAtEdge(tracks, 0, "a", "end")?.left.id).toBe("a");
    expect(cutAtEdge(tracks, 0, "b", "start")?.left.id).toBe("a");
    expect(cutAtEdge(tracks, 0, "b", "end")).toBeNull();
    expect(cutAtEdge(tracks, 0, "a", "start")).toBeNull();
  });

  it("lists every cut of the clip's track for apply to all", () => {
    expect(applyToAllClips(tracks, "c")).toEqual(["a", "c"]);
    expect(applyToAllClips(tracks, "x")).toEqual([]);
    expect(applyToAllClips(tracks, "nope")).toEqual([]);
  });
});

describe("transition window", () => {
  it("puts floor(d / 2) before the cut and the rest after it", () => {
    expect(transitionWindow(100, 11)).toEqual({ start: 95, end: 106, before: 5, after: 6 });
    expect(transitionWindow(100, 10)).toEqual({ start: 95, end: 105, before: 5, after: 5 });
  });

  it("hatches the parts no handle media covers", () => {
    const enough = { before: S, after: S };
    expect(missingBands(S, S / 2, enough, enough)).toEqual([]);
    // The right clip has 0.1 s before its start: the first 0.15 s of the window hold its first frame.
    expect(missingBands(S, S / 2, enough, { before: S / 10, after: 0 })).toEqual([
      { start: S - S / 4, end: S - S / 10 },
    ]);
    // The left clip has nothing after its end: the whole second half holds its last frame.
    expect(missingBands(S, S / 2, { before: 0, after: 0 }, enough)).toEqual([{ start: S, end: S + S / 4 }]);
    // Unknown handles (off video tracks) count as enough.
    expect(missingBands(S, S / 2, null, undefined)).toEqual([]);
  });

  it("draws a block at least MIN_BLOCK_PIXELS wide, centred on the cut", () => {
    expect(blockSpan(S, S / 2, viewport)).toEqual({ x0: 75, x1: 125 });
    expect(blockSpan(S, 2 * frame, viewport)).toEqual({
      x0: 100 - MIN_BLOCK_PIXELS / 2,
      x1: 100 + MIN_BLOCK_PIXELS / 2,
    });
  });
});

describe("transitionHit", () => {
  it("finds the edges and the body of a block in the lower half of the lane", () => {
    expect(transitionHit(76, low(0), tracks, viewport)).toMatchObject({
      cut: { left: { id: "a" } },
      zone: "start",
    });
    expect(transitionHit(100, low(0), tracks, viewport)).toMatchObject({ zone: "body" });
    expect(transitionHit(124, low(0), tracks, viewport)).toMatchObject({ zone: "end" });
  });

  it("misses the upper half, cuts without a transition, other lanes and the ruler", () => {
    expect(transitionHit(100, trackTop(0) + 10, tracks, viewport)).toBeNull();
    expect(transitionHit(400, low(0), tracks, viewport)).toBeNull();
    expect(transitionHit(100, low(1), tracks, viewport)).toBeNull();
    expect(transitionHit(100, 5, tracks, viewport)).toBeNull();
  });

  it("splits a narrow block into its two edges at the cut", () => {
    const narrow: TransitionTrack[] = [
      {
        ...video,
        clips: [
          { id: "a", start: 0, duration: S, transition: fade(2 * frame) },
          { id: "b", start: S, duration: S },
        ],
      },
    ];
    expect(transitionHit(98, low(0), narrow, viewport)).toMatchObject({ zone: "start" });
    expect(transitionHit(102, low(0), narrow, viewport)).toMatchObject({ zone: "end" });
  });
});

describe("cutDropTarget", () => {
  it("snaps to the nearest cut of the lane under the pointer", () => {
    expect(cutDropTarget(110, low(0), tracks, viewport)?.left.id).toBe("a");
    expect(cutDropTarget(390, trackTop(0) + 5, tracks, viewport)?.left.id).toBe("c");
  });

  it("finds nothing far from a cut, off lanes or on audio", () => {
    expect(cutDropTarget(250, low(0), tracks, viewport)).toBeNull();
    expect(cutDropTarget(100, low(1), tracks, viewport)).toBeNull();
    expect(cutDropTarget(100, 5, tracks, viewport)).toBeNull();
  });
});

describe("edgeDragDuration", () => {
  it("grows by twice the drag, in whole frames", () => {
    expect(edgeDragDuration("end", S / 2, 10, viewport.flicksPerPixel, frame)).toBe(70 * frame);
    expect(edgeDragDuration("start", S / 2, -10, viewport.flicksPerPixel, frame)).toBe(70 * frame);
    expect(edgeDragDuration("start", S / 2, 10, viewport.flicksPerPixel, frame)).toBe(30 * frame);
    // Half a pixel at this zoom is one frame of the whole duration: rounded to the nearest frame.
    expect(edgeDragDuration("end", S / 2, 0.2, viewport.flicksPerPixel, frame)).toBe(S / 2);
  });

  it("never goes below two frames", () => {
    expect(edgeDragDuration("end", S / 2, -1000, viewport.flicksPerPixel, frame)).toBe(2 * frame);
  });
});
