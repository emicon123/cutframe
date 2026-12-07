import { describe, expect, it } from "vitest";

import type { Easing } from "@/bindings";
import { clip, S, visual } from "@/features/inspector/testProject";
import { targetProperty } from "@/features/keyframes/keyframes";

import { trackTop, type Viewport } from "./geometry";
import {
  clipOffset,
  diamondY,
  keyDragOffset,
  keyframeHit,
  keyframeMarks,
  movedMarks,
  planKeyDrag,
  pressMarks,
  roundToFrames,
} from "./keyframeMarks";

const F = S / 30;
const key = <T>(time: number, value: T, easing: Easing = "linear") => ({ time, value, easing });

/** 3 s at 1 s: position keys at 0, 1 s; opacity keys at 1 s, 2 s (clip-local). */
const a = clip("a", {
  start: S,
  duration: 3 * S,
  audio: null,
  visual: visual({
    position: { value: { x: 0, y: 0 }, keyframes: [key(0, { x: 0, y: 0 }), key(S, { x: 1, y: 0 })] },
    opacity: { value: 1, keyframes: [key(S, 1), key(2 * S, 0)] },
  }),
});
const b = clip("b", { start: 5 * S, audio: null, visual: visual() });
const tracks = [{ locked: false, clips: [a, b] }];
/** 100 px per second, scrolled to 0. */
const viewport: Viewport = { scroll: 0, flicksPerPixel: S / 100 };
const H = 56;
const y = diamondY(trackTop(0, H), H);

describe("keyframeMarks", () => {
  it("lists one diamond per keyframe time on the selected clips that have keyframes", () => {
    const marks = keyframeMarks(tracks, new Set(["a", "b"]), [{ clip: "a", time: S }]);
    expect([...marks.keys()]).toEqual(["a"]);
    expect(marks.get("a")?.times).toEqual([0, S, 2 * S]);
    expect([...(marks.get("a")?.selected ?? [])]).toEqual([S]);
    expect(keyframeMarks(tracks, new Set(["b"]), []).size).toBe(0);
  });
});

describe("keyframeHit", () => {
  const selected = new Set(["a"]);

  it("finds the diamond under the pointer on a selected clip", () => {
    // Clip-local 1 s is timeline 2 s: x = 200.
    expect(keyframeHit(203, y, tracks, selected, viewport, H)).toEqual({
      clip: "a",
      time: S,
      track: 0,
      locked: false,
    });
    // The first diamond sits on the clip's left edge.
    expect(keyframeHit(96, y + 3, tracks, selected, viewport, H)?.time).toBe(0);
  });

  it("misses away from the diamonds and on unselected clips", () => {
    expect(keyframeHit(250, y, tracks, selected, viewport, H)).toBeNull();
    expect(keyframeHit(200, y - 20, tracks, selected, viewport, H)).toBeNull();
    expect(keyframeHit(200, y, tracks, new Set(["b"]), viewport, H)).toBeNull();
    expect(keyframeHit(200, 5, tracks, selected, viewport, H)).toBeNull();
  });
});

describe("pressMarks", () => {
  const one = { clip: "a", time: 0 };
  const two = { clip: "a", time: S };

  it("keeps a selection that holds the pressed diamond, or selects it alone", () => {
    expect(pressMarks([one, two], two, { ctrl: false, shift: false })).toEqual([one, two]);
    expect(pressMarks([one], two, { ctrl: false, shift: false })).toEqual([two]);
  });

  it("toggles with Ctrl and adds with Shift", () => {
    expect(pressMarks([one, two], two, { ctrl: true, shift: false })).toEqual([one]);
    expect(pressMarks([one], two, { ctrl: true, shift: false })).toEqual([one, two]);
    expect(pressMarks([one], two, { ctrl: false, shift: true })).toEqual([one, two]);
    expect(pressMarks([one, two], two, { ctrl: false, shift: true })).toEqual([one, two]);
  });
});

describe("keyframe drag (F2.58)", () => {
  const ctx = { viewport, frame: F, snapping: false, playhead: 0, markers: [] };

  it("moves every property's keyframe of the dragged diamonds", () => {
    const plan = planKeyDrag([a, b], [{ clip: "a", time: S }]);
    expect(plan.refs.map((ref) => [targetProperty(ref.target), ref.time])).toEqual([
      ["position", S],
      ["opacity", S],
    ]);
    expect(plan.clips.get("a")).toEqual({ start: S, duration: 3 * S });
  });

  it("sends whole frames, rounding halves away from zero like Rust", () => {
    expect(roundToFrames(2.5 * F, F)).toBe(3 * F);
    expect(roundToFrames(-2.5 * F, F)).toBe(-3 * F);
    expect(roundToFrames(0.4 * F, F)).toBe(0);
    const plan = planKeyDrag([a], [{ clip: "a", time: S }]);
    // 10 px is 0.1 s = 3 frames.
    expect(keyDragOffset(plan, ctx, 10)).toEqual({ offset: 3 * F, snap: null });
    expect(keyDragOffset(plan, ctx, -10.4)).toEqual({ offset: -3 * F, snap: null });
  });

  it("clamps per clip so the keyframes stay inside it", () => {
    const plan = planKeyDrag(
      [a],
      [
        { clip: "a", time: S },
        { clip: "a", time: 2 * S },
      ],
    );
    expect(clipOffset(plan, "a", 5 * S, F)).toBe(S);
    expect(clipOffset(plan, "a", -5 * S, F)).toBe(-S);
    expect(movedMarks(plan, 5 * S, F)).toEqual([
      { clip: "a", time: 2 * S },
      { clip: "a", time: 3 * S },
    ]);
  });

  it("snaps a diamond onto the playhead, markers and its clip's edges", () => {
    const plan = planKeyDrag([a], [{ clip: "a", time: S }]);
    const snapping = { ...ctx, snapping: true, playhead: 2.5 * S };
    // Diamond at timeline 2 s; 47 px puts it 3 px before the playhead (8 px snap range).
    expect(keyDragOffset(plan, snapping, 47)).toEqual({ offset: 0.5 * S, snap: 2.5 * S });
    // The clip's end (timeline 4 s) is a target; another diamond (timeline 3 s) is not.
    expect(keyDragOffset(plan, { ...snapping, playhead: 0 }, 197)).toEqual({ offset: 2 * S, snap: 4 * S });
    expect(keyDragOffset(plan, { ...snapping, playhead: 0 }, 97).snap).toBeNull();
    expect(keyDragOffset(plan, { ...snapping, playhead: 0, markers: [3 * S] }, 97)).toEqual({
      offset: S,
      snap: 3 * S,
    });
    // Alt (snapping off) does not snap.
    expect(keyDragOffset(plan, { ...snapping, snapping: false }, 47).snap).toBeNull();
  });
});
