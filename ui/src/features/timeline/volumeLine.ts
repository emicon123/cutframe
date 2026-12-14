/**
 * The volume line on clips with sound: where it is drawn, hit-testing, and the gain a vertical
 * drag sends to `setClipProperty` (the inspector's volume, `AudioProps.volume`). Pure.
 *
 * The line spans the clip body: its bottom is 0 %, its top `MAX_VOLUME_PERCENT`, on the same
 * linear scale as the inspector's volume slider (`volumeToSlider`). A drag is relative to the
 * press, so grabbing the line a few pixels off does not make it jump; the value it sends is still
 * absolute (ADR-0006). A keyframed volume is drawn dimmed at its static value and cannot be
 * dragged: the inspector's keyframes stay the way to edit it.
 */
import type { ClipId } from "@/bindings";
import { type AnimClip, isAnimated } from "@/features/keyframes/keyframes";
import {
  formatDecibels,
  formatVolume,
  gainFromPercent,
  MAX_VOLUME_PERCENT,
  volumeFromSlider,
  volumeToSlider,
} from "@/features/inspector/values";
import { t } from "@/i18n";

import { BODY_TOP, trackAt, trackTop, type Viewport } from "./geometry";
import { hitTest, type HitTrack } from "./hitTest";

/** Space between the clip body's edges and the line at 0 % and at the maximum. */
const VOLUME_LINE_INSET = 2;
/** A press this close to the line (px, vertically) grabs it. */
export const VOLUME_LINE_HIT = 4;
/** Shift divides the drag by this for fine steps. */
export const FINE_VOLUME_FACTOR = 10;

/** The vertical span of the line in a lane whose top is `top`: y at 0 % and at the maximum. */
export function volumeSpan(top: number, trackHeight: number): { bottom: number; top: number } {
  return {
    bottom: top + trackHeight - BODY_TOP - VOLUME_LINE_INSET,
    top: top + BODY_TOP + VOLUME_LINE_INSET,
  };
}

/** The y of the line for `gain` within `span`. */
export function volumeY(gain: number, span: { bottom: number; top: number }): number {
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

/** Whether the volume of `clip` is keyframed, so the line is dimmed and not draggable. */
export const volumeAnimated = (clip: AnimClip): boolean => isAnimated(clip, "volume");

export type VolumeTrack = Omit<HitTrack, "clips"> & { clips: readonly AnimClip[] };

export type VolumeHit = {
  clip: ClipId;
  track: number;
  gain: number;
  /** The line's span in the lane, for the drag's scale. */
  span: { bottom: number; top: number };
  /** The track is locked or the volume is keyframed: no drag. */
  locked: boolean;
};

/**
 * The volume line under (`x`, `y`): on the body of a clip with sound (not its trim zones),
 * within `VOLUME_LINE_HIT` px of the line. `null` elsewhere.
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
  const gain = clipVolume(clip);
  if (Math.abs(y - volumeY(gain, span)) > VOLUME_LINE_HIT) return null;
  return { clip: clip.id, track: index, gain, span, locked: track.locked || volumeAnimated(clip) };
}
