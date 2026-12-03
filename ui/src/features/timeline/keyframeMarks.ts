/**
 * Keyframe diamonds on the selected clips (F2.58; design `effects.md` §2): where they are drawn,
 * hit-testing, and the offset a drag sends to `moveKeyframes`. Pure. A diamond stands for every
 * property's keyframe of one clip at one time; dragging it moves them together. The offset is
 * absolute from the drag start (ADR-0006), on whole frames and snapped like clip drags; Rust
 * rounds and clamps it the same way per clip, and rejects collisions.
 */
import type { ClipId, Time } from "@/bindings";
import {
  type AnimClip,
  clipKeyTimes,
  type KeyMark,
  refsForMarks,
  sameMark,
} from "@/features/keyframes/keyframes";

import { timeToX, trackAt, trackTop, type Viewport } from "./geometry";
import { SNAP_PIXELS, snap } from "./snapping";

/** Half the diamond's width and height, CSS px. */
export const DIAMOND_RADIUS = 5;
/** A press this close to a diamond's centre (px) grabs it. */
const DIAMOND_HIT = DIAMOND_RADIUS + 2;
/** Space from the clip body's bottom to the diamonds' centre line (above the clip markers). */
const DIAMOND_BOTTOM_OFFSET = 14;

/** The y of the diamonds of a lane whose top is `top`. */
export function diamondY(top: number, trackHeight: number): number {
  return top + trackHeight - DIAMOND_BOTTOM_OFFSET;
}

/** What the diamond code needs of a track. */
export type MarkTrack = { locked: boolean; clips: readonly AnimClip[] };

/** The diamonds of one clip: clip-local times, and which of them are selected. */
export type ClipMarks = { times: readonly Time[]; selected: ReadonlySet<Time> };

/** The diamonds to draw: the selected clips that have keyframes, by clip id. */
export function keyframeMarks(
  tracks: readonly MarkTrack[],
  selectedClips: ReadonlySet<ClipId>,
  selectedMarks: readonly KeyMark[],
): Map<ClipId, ClipMarks> {
  const marks = new Map<ClipId, ClipMarks>();
  for (const track of tracks)
    for (const clip of track.clips) {
      if (!selectedClips.has(clip.id)) continue;
      const times = clipKeyTimes(clip);
      if (times.length === 0) continue;
      const selected = new Set(
        selectedMarks.filter((mark) => mark.clip === clip.id).map((mark) => mark.time),
      );
      marks.set(clip.id, { times, selected });
    }
  return marks;
}

export type MarkHit = KeyMark & { track: number; locked: boolean };

/** The diamond of a selected clip under (`x`, `y`), the nearest one when several are in reach. */
export function keyframeHit(
  x: number,
  y: number,
  tracks: readonly MarkTrack[],
  selectedClips: ReadonlySet<ClipId>,
  viewport: Viewport,
  trackHeight: number,
): MarkHit | null {
  const index = trackAt(y, tracks.length, trackHeight);
  const track = index === null ? undefined : tracks[index];
  if (index === null || !track) return null;
  if (Math.abs(y - diamondY(trackTop(index, trackHeight), trackHeight)) > DIAMOND_HIT) return null;
  let best: MarkHit | null = null;
  let bestDistance = Infinity;
  for (const clip of track.clips) {
    if (!selectedClips.has(clip.id)) continue;
    for (const time of clipKeyTimes(clip)) {
      const distance = Math.abs(timeToX(clip.start + time, viewport) - x);
      if (distance <= DIAMOND_HIT && distance < bestDistance) {
        bestDistance = distance;
        best = { clip: clip.id, time, track: index, locked: track.locked };
      }
    }
  }
  return best;
}

/**
 * The marks selected by a press on `mark`: a plain press keeps a selection that holds it (to drag
 * them together) or selects it alone; Ctrl toggles it; Shift adds it.
 */
export function pressMarks(
  current: readonly KeyMark[],
  mark: KeyMark,
  mods: { ctrl: boolean; shift: boolean },
): KeyMark[] {
  const has = current.some((m) => sameMark(m, mark));
  if (mods.ctrl) return has ? current.filter((m) => !sameMark(m, mark)) : [...current, mark];
  if (mods.shift) return has ? [...current] : [...current, mark];
  return has ? [...current] : [mark];
}

export type KeyDragPlan = {
  /** The dragged diamonds, as they were when the drag started. */
  marks: readonly KeyMark[];
  /** Their keyframes (what `moveKeyframes` sends). */
  refs: ReturnType<typeof refsForMarks>;
  /** Per clip with dragged diamonds: its start and duration. */
  clips: ReadonlyMap<ClipId, { start: Time; duration: Time }>;
};

/** The drag of `marks` on `clips` (the clips' state when the drag starts). */
export function planKeyDrag(clips: readonly AnimClip[], marks: readonly KeyMark[]): KeyDragPlan {
  const info = new Map<ClipId, { start: Time; duration: Time }>();
  for (const clip of clips)
    if (marks.some((mark) => mark.clip === clip.id))
      info.set(clip.id, { start: clip.start, duration: clip.duration });
  const kept = marks.filter((mark) => info.has(mark.clip));
  return { marks: kept, refs: refsForMarks(clips, kept), clips: info };
}

/** `offset` rounded to whole frames, halves away from zero (as `moveKeyframes` does). */
export function roundToFrames(offset: number, frame: number): Time {
  if (!(frame > 0)) return Math.round(offset);
  const frames = Math.sign(offset) * Math.round(Math.abs(offset) / frame);
  return frames * frame + 0;
}

/**
 * The offset `moveKeyframes` applies to one clip's diamonds: rounded to frames, then clamped so
 * they stay inside the clip (Rust's rule, per clip).
 */
export function clipOffset(plan: KeyDragPlan, clip: ClipId, offset: Time, frame: number): Time {
  const info = plan.clips.get(clip);
  const times = plan.marks.filter((mark) => mark.clip === clip).map((mark) => mark.time);
  const rounded = roundToFrames(offset, frame);
  if (!info || times.length === 0) return rounded;
  const lo = -Math.min(...times);
  const hi = info.duration - Math.max(...times);
  return Math.min(Math.max(rounded, Math.min(lo, 0)), Math.max(hi, 0));
}

/** Where the dragged diamonds land for `offset`: the marks Rust will have after the move. */
export function movedMarks(plan: KeyDragPlan, offset: Time, frame: number): KeyMark[] {
  return plan.marks.map((mark) => ({
    clip: mark.clip,
    time: mark.time + clipOffset(plan, mark.clip, offset, frame),
  }));
}

export type KeyDragContext = {
  viewport: Viewport;
  frame: number;
  /** The snapping preference, and Alt not held. */
  snapping: boolean;
  playhead: Time;
  /** Timeline marker times. */
  markers: readonly Time[];
};

export type KeyDragResult = { offset: Time; snap: Time | null };

/**
 * The `moveKeyframes` offset for a pointer `dx` px right of the press: whole frames, snapped like
 * a clip drag (a dragged diamond onto the playhead, a marker or its clip's edges). Other diamonds
 * are no targets: landing on a keyframe of the same property is a collision Rust rejects.
 */
export function keyDragOffset(plan: KeyDragPlan, ctx: KeyDragContext, dx: number): KeyDragResult {
  const fpp = ctx.viewport.flicksPerPixel;
  let offset = roundToFrames(dx * fpp, ctx.frame);
  let line: Time | null = null;
  if (ctx.snapping) {
    const candidates = plan.marks.map((mark) => (plan.clips.get(mark.clip)?.start ?? 0) + mark.time + offset);
    const targets = [ctx.playhead, ...ctx.markers];
    for (const info of plan.clips.values()) targets.push(info.start, info.start + info.duration);
    const { delta, target } = snap(candidates, targets, SNAP_PIXELS * fpp);
    if (target !== null) {
      offset = roundToFrames(offset + delta, ctx.frame);
      line = target;
    }
  }
  // The snap line only where every clip lets the diamonds go that far.
  const clamped = [...plan.clips.keys()].every(
    (clip) => clipOffset(plan, clip, offset, ctx.frame) === offset,
  );
  return { offset, snap: clamped ? line : null };
}
