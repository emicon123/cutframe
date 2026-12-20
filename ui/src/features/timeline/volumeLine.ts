/**
 * The volume line ("rubber band") on clips with sound (design `audio-basics.md` §6.2): where it is
 * drawn, its keyframe points, hit-testing, and the values a drag sends. Pure.
 *
 * The line spans the clip body: its bottom is 0 %, its top `MAX_VOLUME_PERCENT`, on the same
 * linear scale as the inspector's volume slider (`volumeToSlider`). A static volume is a straight
 * line that a vertical drag moves (`setClipProperty` volume). A keyframed volume is drawn as its
 * real curve: a point per keyframe and segments by the easing of the keyframe that starts them
 * (the gain is linear in the curve value and the line's y is linear in the gain, so a Bézier easing
 * drawn through the segment box is exact). Points are dragged in time and value as one
 * `setVolumeKeyframe` gesture; a segment between them is not draggable (Ctrl+click adds a point).
 * Drags are relative to the press, so grabbing a few pixels off does not make the value jump; the
 * values sent are still absolute (ADR-0006).
 */
import type { ClipId, Easing, Time } from "@/bindings";
import { bezierOf } from "@/features/keyframes/easing";
import { type AnimClip, keyframesOf } from "@/features/keyframes/keyframes";
import {
  formatDecibels,
  formatVolume,
  gainFromPercent,
  MAX_VOLUME_PERCENT,
  volumeFromSlider,
  volumeToSlider,
} from "@/features/inspector/values";
import { t } from "@/i18n";

import { BODY_TOP, timeToX, trackAt, trackTop, xToTime, type Viewport } from "./geometry";
import { hitTest, type HitTrack } from "./hitTest";
import { SNAP_PIXELS, snap, toFrameGrid } from "./snapping";

/** Space between the clip body's edges and the line at 0 % and at the maximum. */
const VOLUME_LINE_INSET = 2;
/** A press this close to the line (px, vertically) grabs it. */
export const VOLUME_LINE_HIT = 4;
/** Shift divides the drag by this for fine steps. */
export const FINE_VOLUME_FACTOR = 10;
/** Radius of a drawn keyframe point (a 6 px circle). */
export const VOLUME_POINT_RADIUS = 3;
/** A press this close to a point's centre (px) grabs it. */
export const VOLUME_POINT_HIT = VOLUME_POINT_RADIUS + 3;

export type VolumeSpan = { bottom: number; top: number };

/** The vertical span of the line in a lane whose top is `top`: y at 0 % and at the maximum. */
export function volumeSpan(top: number, trackHeight: number): VolumeSpan {
  return {
    bottom: top + trackHeight - BODY_TOP - VOLUME_LINE_INSET,
    top: top + BODY_TOP + VOLUME_LINE_INSET,
  };
}

/** The y of the line for `gain` within `span`. */
export function volumeY(gain: number, span: VolumeSpan): number {
  return span.bottom - (volumeToSlider(gain) / MAX_VOLUME_PERCENT) * (span.bottom - span.top);
}

/**
 * The gain a drag sends: the gain at the press moved by `dy` px (down is quieter) over a span of
 * `height` px. A normal drag snaps to 100 % near it, as the slider does; a fine one (Shift) moves
 * a tenth as fast and does not snap.
 */
export function volumeDragGain(startGain: number, dy: number, height: number, fine: boolean): number {
  if (!(height > 0)) return startGain;
  const scale = fine ? FINE_VOLUME_FACTOR : 1;
  const percent = volumeToSlider(startGain) - (dy / height) * (MAX_VOLUME_PERCENT / scale);
  return fine ? gainFromPercent(percent) : volumeFromSlider(percent);
}

/** The readout next to the pointer while dragging: percent and dB, as the inspector shows them. */
export function volumeReadoutText(gain: number): string {
  return t.timeline.volumeReadout(formatVolume(gain), formatDecibels(gain));
}

/** The static volume of a clip with sound (1 when unset). */
export function clipVolume(clip: AnimClip): number {
  return clip.audio?.volume.value ?? 1;
}

/** Whether `clip` gets a volume line: it makes sound. */
export const hasVolumeLine = (clip: AnimClip): boolean => clip.audio != null;

/** A volume keyframe as the line draws it: clip-local time, gain, and the easing to the next one. */
export type VolumeKey = { time: Time; gain: number; easing: Easing };

/** The volume keyframes of `clip`, sorted by time; empty for a static volume. */
export function volumeKeys(clip: AnimClip): VolumeKey[] {
  const fallback = clipVolume(clip);
  return (clip.audio?.volume.keyframes ?? []).map((key) => ({
    time: key.time,
    gain: key.value ?? fallback,
    easing: key.easing,
  }));
}

/** Whether the volume of `clip` is keyframed, so the line is a curve with points. */
export const volumeAnimated = (clip: AnimClip): boolean => keyframesOf(clip, "volume").length > 0;

/** One step of the line's path, in canvas CSS px. */
export type PathOp =
  | { kind: "line"; x: number; y: number }
  | { kind: "bezier"; c1x: number; c1y: number; c2x: number; c2y: number; x: number; y: number };

/** The line of a clip drawn from `left` to `right` (its box on the canvas): a start and steps. */
export type VolumePath = { x: number; y: number; ops: PathOp[] };

/**
 * The path of `clip`'s volume line: straight at the static volume, or through its keyframes, held
 * flat before the first and after the last. `x` is the clip's left edge on the canvas.
 */
export function volumePath(clip: AnimClip, x: number, span: VolumeSpan, flicksPerPixel: number): VolumePath {
  const right = x + clip.duration / flicksPerPixel;
  const keys = volumeKeys(clip);
  const first = keys[0];
  if (!first) {
    const y = volumeY(clipVolume(clip), span);
    return { x, y, ops: [{ kind: "line", x: right, y }] };
  }
  const px = (key: VolumeKey) => x + key.time / flicksPerPixel;
  const ops: PathOp[] = [];
  const y0 = volumeY(first.gain, span);
  ops.push({ kind: "line", x: px(first), y: y0 });
  for (let i = 1; i < keys.length; i++) {
    const a = keys[i - 1];
    const b = keys[i];
    if (!a || !b) continue;
    const ax = px(a);
    const ay = volumeY(a.gain, span);
    const bx = px(b);
    const by = volumeY(b.gain, span);
    const curve = bezierOf(a.easing);
    if (!curve) {
      // Hold: the value stays until the next keyframe, then jumps.
      ops.push({ kind: "line", x: bx, y: ay }, { kind: "line", x: bx, y: by });
    } else if (a.easing === "linear") {
      ops.push({ kind: "line", x: bx, y: by });
    } else {
      ops.push({
        kind: "bezier",
        c1x: ax + curve.x1 * (bx - ax),
        c1y: ay + curve.y1 * (by - ay),
        c2x: ax + curve.x2 * (bx - ax),
        c2y: ay + curve.y2 * (by - ay),
        x: bx,
        y: by,
      });
    }
  }
  const last = keys[keys.length - 1] ?? first;
  ops.push({ kind: "line", x: right, y: volumeY(last.gain, span) });
  return { x, y: y0, ops };
}

/** A cubic Bézier coordinate from (0) to (1) with control coordinates `p1`, `p2`, at `s`. */
const cubic = (p1: number, p2: number, s: number) =>
  3 * (1 - s) * (1 - s) * s * p1 + 3 * (1 - s) * s * s * p2 + s * s * s;

/**
 * The gain the drawn line shows at clip-local `time` (for drawing the fade ramps up to it). View
 * math only: Rust evaluates the real value; this follows the same easing curves.
 */
export function drawnGainAt(clip: AnimClip, time: Time): number {
  const keys = volumeKeys(clip);
  const first = keys[0];
  if (!first) return clipVolume(clip);
  if (time <= first.time) return first.gain;
  for (let i = 1; i < keys.length; i++) {
    const a = keys[i - 1];
    const b = keys[i];
    if (!a || !b || time >= b.time) continue;
    const s = (time - a.time) / (b.time - a.time || 1);
    const curve = bezierOf(a.easing);
    if (!curve) return a.gain;
    // Solve x(u) = s by bisection (x is monotonic for x1, x2 in 0..=1), then take y(u).
    let lo = 0;
    let hi = 1;
    for (let step = 0; step < 24; step++) {
      const mid = (lo + hi) / 2;
      if (cubic(curve.x1, curve.x2, mid) < s) lo = mid;
      else hi = mid;
    }
    const eased = cubic(curve.y1, curve.y2, (lo + hi) / 2);
    return a.gain + (b.gain - a.gain) * eased;
  }
  return keys[keys.length - 1]?.gain ?? first.gain;
}

export type VolumeTrack = Omit<HitTrack, "clips"> & { clips: readonly AnimClip[] };

export type VolumeHit = {
  clip: ClipId;
  track: number;
  gain: number;
  /** The line's span in the lane, for the drag's scale. */
  span: VolumeSpan;
  /** The track is locked: no edit at all. */
  locked: boolean;
  /** The volume is keyframed: the line is a curve and a plain drag on it does nothing. */
  animated: boolean;
};

/** The y of the drawn line of `clip` at canvas `x` (its left edge at `left`). */
function lineYAt(clip: AnimClip, x: number, left: number, span: VolumeSpan, flicksPerPixel: number): number {
  const local = Math.min(Math.max(0, (x - left) * flicksPerPixel), clip.duration);
  return volumeY(drawnGainAt(clip, local), span);
}

/**
 * The volume line under (`x`, `y`): on the body of a clip with sound (not its trim zones),
 * within `VOLUME_LINE_HIT` px of the line (of the curve, for a keyframed volume). `null` elsewhere.
 */
export function volumeLineHit(
  x: number,
  y: number,
  tracks: readonly VolumeTrack[],
  viewport: Viewport,
  trackHeight: number,
): VolumeHit | null {
  const index = trackAt(y, tracks.length, trackHeight);
  const track = index === null ? undefined : tracks[index];
  if (index === null || !track) return null;
  const hit = hitTest(x, y, tracks, viewport, trackHeight);
  if (hit.kind !== "clip" || hit.zone !== "body") return null;
  const clip = track.clips.find((c) => c.id === hit.clip.id);
  if (!clip || !hasVolumeLine(clip)) return null;
  const span = volumeSpan(trackTop(index, trackHeight), trackHeight);
  const left = timeToX(clip.start, viewport);
  if (Math.abs(y - lineYAt(clip, x, left, span, viewport.flicksPerPixel)) > VOLUME_LINE_HIT) return null;
  return {
    clip: clip.id,
    track: index,
    gain: clipVolume(clip),
    span,
    locked: track.locked,
    animated: volumeAnimated(clip),
  };
}

export type VolumePointHit = {
  clip: ClipId;
  track: number;
  /** The keyframe's clip-local time (what `setVolumeKeyframe` calls `key`). */
  key: Time;
  gain: number;
  span: VolumeSpan;
  /** The clip's place, for the drag's time limits and the toggle's timeline time. */
  start: Time;
  duration: Time;
  locked: boolean;
};

/** The keyframe point of a volume line under (`x`, `y`), the nearest one when several are in reach. */
export function volumePointHit(
  x: number,
  y: number,
  tracks: readonly VolumeTrack[],
  viewport: Viewport,
  trackHeight: number,
): VolumePointHit | null {
  const index = trackAt(y, tracks.length, trackHeight);
  const track = index === null ? undefined : tracks[index];
  if (index === null || !track) return null;
  const span = volumeSpan(trackTop(index, trackHeight), trackHeight);
  let best: VolumePointHit | null = null;
  let bestDistance = Infinity;
  for (const clip of track.clips) {
    if (!hasVolumeLine(clip)) continue;
    const left = timeToX(clip.start, viewport);
    const right = left + clip.duration / viewport.flicksPerPixel;
    if (x < left - VOLUME_POINT_HIT || x > right + VOLUME_POINT_HIT) continue;
    for (const key of volumeKeys(clip)) {
      const distance = Math.hypot(left + key.time / viewport.flicksPerPixel - x, volumeY(key.gain, span) - y);
      if (distance <= VOLUME_POINT_HIT && distance < bestDistance) {
        bestDistance = distance;
        best = {
          clip: clip.id,
          track: index,
          key: key.time,
          gain: key.gain,
          span,
          start: clip.start,
          duration: clip.duration,
          locked: track.locked,
        };
      }
    }
  }
  return best;
}

/**
 * The timeline time a Ctrl/Cmd+click at `x` toggles a volume keyframe at (`toggleKeyframe`): on a
 * point, its own time (so the click removes it); elsewhere the nearest project frame under the
 * pointer, kept inside the clip.
 */
export function volumeToggleTime(
  x: number,
  clip: { start: Time; duration: Time },
  point: Time | null,
  viewport: Viewport,
  frame: number,
): Time {
  if (point !== null) return clip.start + point;
  const time = toFrameGrid(xToTime(x, viewport), frame);
  return Math.min(Math.max(time, clip.start), clip.start + clip.duration);
}

export type PointDragContext = {
  flicksPerPixel: number;
  /** Flicks per project frame: keyframes land on frames of the timeline. */
  frame: number;
  /** The snapping preference, and Alt not held. */
  snapping: boolean;
  /** Clip-local times the point snaps to (its clip's edges, the playhead, markers). */
  targets: readonly Time[];
};

export type PointDragValue = { time: Time; value: number };

export type PointDragResult = PointDragValue & {
  /** The timeline time of the snap line, if the time snapped. */
  snap: Time | null;
};

/**
 * Where a dragged point goes for a pointer `dx`, `dy` px from the press (`setVolumeKeyframe`):
 * the time on a frame of the timeline, snapped and kept inside the clip; the value as a volume
 * line drag (`volumeDragGain`, from `anchor`, which the caller moves when Shift toggles).
 */
export function volumePointDrag(
  point: Pick<VolumePointHit, "key" | "span" | "start" | "duration">,
  anchor: { gain: number; dy: number; fine: boolean },
  dx: number,
  ctx: PointDragContext,
): PointDragResult {
  const fpp = ctx.flicksPerPixel;
  let time = toFrameGrid(point.start + point.key + dx * fpp, ctx.frame) - point.start;
  let line: Time | null = null;
  if (ctx.snapping) {
    const { delta, target } = snap([time], ctx.targets, SNAP_PIXELS * fpp);
    if (target !== null) {
      time += delta;
      line = point.start + target;
    }
  }
  time = Math.min(Math.max(time, 0), point.duration);
  const value = volumeDragGain(anchor.gain, anchor.dy, point.span.bottom - point.span.top, anchor.fine);
  return { time, value, snap: line };
}
