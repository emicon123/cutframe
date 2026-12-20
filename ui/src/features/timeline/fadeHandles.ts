/**
 * Fade handles on clips with sound (design `audio-basics.md` §6.1, F2.79): a small square at the
 * top of the clip body at `start + fadeIn` and at `end − fadeOut`. Dragging one inward lengthens
 * the fade through the existing `setClipProperty(fadeIn / fadeOut)` gesture; Rust clamps it again.
 * Pure: geometry, hit-testing and the value a drag sends.
 */
import type { ClipId, Time } from "@/bindings";
import type { AnimClip } from "@/features/keyframes/keyframes";
import { formatFade } from "@/features/inspector/values";
import { t } from "@/i18n";

import { BODY_TOP, timeToX, trackAt, trackTop, type Viewport } from "./geometry";
import type { VolumeTrack } from "./volumeLine";

/** Side of the drawn square, CSS px. */
export const FADE_HANDLE_SIZE = 7;
/** The band at the top of the clip body where a press grabs a handle (above the trim zones). */
export const FADE_HANDLE_BAND = 8;
/** A press this far (px) left or right of a handle's centre still grabs it. */
const FADE_HANDLE_REACH = FADE_HANDLE_SIZE / 2 + 2;
/** Lanes lower than this get no handles: there is no room for them above the label. */
export const MIN_FADE_TRACK_HEIGHT = 28;

export type FadeEdge = "in" | "out";

/** What the fade code needs of a clip. */
export type FadeClip = Pick<AnimClip, "id" | "start" | "duration" | "audio">;

/** The fade lengths of a clip with sound (0 when it has none). */
export function clipFades(clip: FadeClip): { fadeIn: Time; fadeOut: Time } {
  return { fadeIn: clip.audio?.fadeIn ?? 0, fadeOut: clip.audio?.fadeOut ?? 0 };
}

/** Whether lanes of `trackHeight` px draw fade handles. */
export const showsFadeHandles = (trackHeight: number): boolean => trackHeight >= MIN_FADE_TRACK_HEIGHT;

/**
 * The x of the knee of a fade (where it reaches full volume), and the centre of its handle: the
 * knee kept far enough inside the clip that the whole square is on it.
 */
export function fadeHandleX(
  clip: FadeClip,
  edge: FadeEdge,
  viewport: Viewport,
): { knee: number; handle: number } {
  const left = timeToX(clip.start, viewport);
  const right = left + clip.duration / viewport.flicksPerPixel;
  const { fadeIn, fadeOut } = clipFades(clip);
  const knee =
    edge === "in" ? left + fadeIn / viewport.flicksPerPixel : right - fadeOut / viewport.flicksPerPixel;
  const half = FADE_HANDLE_SIZE / 2;
  const handle =
    right - left < FADE_HANDLE_SIZE
      ? (left + right) / 2
      : Math.min(Math.max(knee, left + half), right - half);
  return { knee, handle };
}

/** The y of the top of the handles (and of the grab band) in a lane whose top is `top`. */
export const fadeHandleTop = (top: number): number => top + BODY_TOP;

export type FadeHandleHit = {
  clip: ClipId;
  track: number;
  edge: FadeEdge;
  /** The fade's length when the press happened. */
  fade: Time;
  /** The longest the fade may get: the clip's length minus the other fade. */
  maxFade: Time;
};

/**
 * The fade handle under (`x`, `y`): in the top band of the body of a clip with sound on an
 * unlocked track, near a handle. When both handles of a short clip are in reach, the nearer one
 * wins. `null` elsewhere, and in lanes too low for handles.
 */
export function fadeHandleHit(
  x: number,
  y: number,
  tracks: readonly VolumeTrack[],
  viewport: Viewport,
  trackHeight: number,
): FadeHandleHit | null {
  if (!showsFadeHandles(trackHeight)) return null;
  const index = trackAt(y, tracks.length, trackHeight);
  const track = index === null ? undefined : tracks[index];
  if (index === null || !track || track.locked) return null;
  const top = fadeHandleTop(trackTop(index, trackHeight));
  if (y < top || y > top + FADE_HANDLE_BAND) return null;
  let best: FadeHandleHit | null = null;
  let bestDistance = Infinity;
  for (const clip of track.clips) {
    if (clip.audio == null || clip.duration / viewport.flicksPerPixel < FADE_HANDLE_SIZE) continue;
    const { fadeIn, fadeOut } = clipFades(clip);
    for (const edge of ["in", "out"] as const) {
      const distance = Math.abs(fadeHandleX(clip, edge, viewport).handle - x);
      if (distance > FADE_HANDLE_REACH || distance >= bestDistance) continue;
      bestDistance = distance;
      const fade = edge === "in" ? fadeIn : fadeOut;
      const other = edge === "in" ? fadeOut : fadeIn;
      best = { clip: clip.id, track: index, edge, fade, maxFade: Math.max(0, clip.duration - other) };
    }
  }
  return best;
}

/**
 * The fade length for a pointer `inward` px from the press towards the clip's middle (right for a
 * fade in, left for a fade out): whole project frames unless `fine` (Shift), within
 * `0..=maxFade`.
 */
export function fadeDragValue(
  start: Time,
  inward: number,
  flicksPerPixel: number,
  frame: number,
  fine: boolean,
  maxFade: Time,
): Time {
  const raw = start + inward * flicksPerPixel;
  const snapped = !fine && frame > 0 ? Math.round(raw / frame) * frame : Math.round(raw);
  return Math.min(Math.max(snapped, 0), Math.max(0, maxFade));
}

/** The readout while a handle is dragged: "Fade in 1.2 s". */
export function fadeReadoutText(edge: FadeEdge, fade: Time): string {
  const seconds = formatFade(fade);
  return edge === "in" ? t.timeline.fadeInReadout(seconds) : t.timeline.fadeOutReadout(seconds);
}
