/**
 * Transitions on the timeline (task 0550, design `effects.md` §2, §4.5): cuts between adjacent
 * clips of a video track, the window of a transition around its cut, the no-handle bands drawn
 * hatched, hit-testing of transition blocks and cuts, and the edge drag as absolute durations.
 * Pure functions; coordinates are CSS px relative to the canvas, times are flicks.
 */
import { type ClipId, type Handles, MIN_TRANSITION_FRAMES, type Time, type TrackKind } from "@/bindings";

import { RULER_HEIGHT, TRACK_HEIGHT, timeToX, trackAt, trackTop, type Viewport } from "./geometry";

/** A selected cut: the clip before it, which stores the transition (UI view state). */
export type CutSelection = { clip: ClipId };

/** What the transition code needs of a clip. */
export type TransitionClip = {
  id: ClipId;
  start: Time;
  duration: Time;
  transition?: { duration: Time; missing: boolean; effect: { id: string } } | null;
  handles?: Handles | null;
};

/** What the transition code needs of a track. */
export type TransitionTrack = {
  id: string;
  kind: TrackKind;
  locked: boolean;
  clips: readonly TransitionClip[];
};

/** A cut between two touching clips of a video track. */
export type Cut<C extends TransitionClip = TransitionClip> = {
  /** Track index. */
  track: number;
  left: C;
  right: C;
  /** `left.start + left.duration`, which equals `right.start`. */
  time: Time;
};

/** The clip body inside a lane, as the renderer draws it. */
const BODY_TOP = 3;
/** Edge grab zone of a transition block, in px. */
const EDGE_PIXELS = 6;
/** A transition block is never drawn or hit narrower than this, centred on its cut. */
export const MIN_BLOCK_PIXELS = 12;
/** A library drag snaps to a cut this close to the pointer, in px. */
export const CUT_DROP_PIXELS = 32;

/** The cuts of a clip list, and the track index they were found for. */
const cutLists = new WeakMap<readonly TransitionClip[], { index: number; cuts: readonly Cut[] }>();

/**
 * The cuts of `track` in time order; none off video tracks. Found once per clip list: every draw
 * and pointer move asks for them, and a list from Rust is never changed in place.
 */
export function cutsOf<C extends TransitionClip>(
  track: Omit<TransitionTrack, "clips"> & { clips: readonly C[] },
  index: number,
): readonly Cut<C>[] {
  if (track.kind !== "video") return [];
  const known = cutLists.get(track.clips);
  // The entry was built from this very list, so its clips are of type `C`.
  if (known?.index === index) return known.cuts as readonly Cut<C>[];
  const clips = [...track.clips].sort((a, b) => a.start - b.start);
  const cuts: Cut<C>[] = [];
  for (let i = 0; i + 1 < clips.length; i++) {
    const left = clips[i];
    const right = clips[i + 1];
    if (!left || !right) continue;
    const time = left.start + left.duration;
    if (time === right.start) cuts.push({ track: index, left, right, time });
  }
  cutLists.set(track.clips, { index, cuts });
  return cuts;
}

/** The cut after `clip`, wherever it is; `null` when the clip has no touching next clip. */
export function locateCut<C extends TransitionClip>(
  tracks: readonly (Omit<TransitionTrack, "clips"> & { clips: readonly C[] })[],
  clip: ClipId,
): Cut<C> | null {
  for (const [index, track] of tracks.entries()) {
    if (!track.clips.some((c) => c.id === clip)) continue;
    return cutsOf(track, index).find((cut) => cut.left.id === clip) ?? null;
  }
  return null;
}

/** The window `[cut - a, cut + b)` of a transition of `duration`, with `a = floor(d / 2)` (§4.5). */
export function transitionWindow(cut: Time, duration: Time) {
  const before = Math.floor(duration / 2);
  const after = duration - before;
  return { start: cut - before, end: cut + after, before, after };
}

export type Band = { start: Time; end: Time };

/**
 * The parts of a transition's window that source media does not cover (the renderer holds the
 * edge frame there, §4.5): before the cut the right clip starts early and needs `before` handle
 * media; after it the left clip runs on and needs `after`. Unknown handles count as enough.
 */
export function missingBands(
  cut: Time,
  duration: Time,
  left: Handles | null | undefined,
  right: Handles | null | undefined,
): Band[] {
  const window = transitionWindow(cut, duration);
  const bands: Band[] = [];
  if (right && right.before < window.before) bands.push({ start: window.start, end: cut - right.before });
  if (left && left.after < window.after) bands.push({ start: cut + left.after, end: window.end });
  return bands;
}

/** The x range a transition block is drawn and hit in: its window, at least `MIN_BLOCK_PIXELS`. */
export function blockSpan(cut: Time, duration: Time, viewport: Viewport): { x0: number; x1: number } {
  const window = transitionWindow(cut, duration);
  const x0 = timeToX(window.start, viewport);
  const x1 = timeToX(window.end, viewport);
  if (x1 - x0 >= MIN_BLOCK_PIXELS) return { x0, x1 };
  const center = timeToX(cut, viewport);
  return { x0: center - MIN_BLOCK_PIXELS / 2, x1: center + MIN_BLOCK_PIXELS / 2 };
}

/** The vertical band of a lane that transition blocks use: the lower half of the clip body. */
export function blockRows(top: number, trackHeight: number): { y0: number; y1: number } {
  const body = trackHeight - BODY_TOP * 2;
  return { y0: top + BODY_TOP + Math.round(body / 2), y1: top + trackHeight - BODY_TOP };
}

export type TransitionZone = "start" | "end" | "body";

export type TransitionHit<C extends TransitionClip = TransitionClip> = {
  cut: Cut<C>;
  zone: TransitionZone;
};

/**
 * The transition block under (`x`, `y`), and which part: its left or right edge (a duration
 * drag) or its body. A block narrower than three edge zones has no body: each side of the cut is
 * the edge on that side. `null` off transitions.
 */
export function transitionHit<C extends TransitionClip>(
  x: number,
  y: number,
  tracks: readonly (Omit<TransitionTrack, "clips"> & { clips: readonly C[] })[],
  viewport: Viewport,
  trackHeight = TRACK_HEIGHT,
): TransitionHit<C> | null {
  if (y < RULER_HEIGHT) return null;
  const index = trackAt(y, tracks.length, trackHeight);
  const track = index === null ? undefined : tracks[index];
  if (index === null || !track) return null;
  const rows = blockRows(trackTop(index, trackHeight), trackHeight);
  if (y < rows.y0 || y > rows.y1) return null;
  for (const cut of cutsOf(track, index)) {
    const transition = cut.left.transition;
    if (!transition) continue;
    const { x0, x1 } = blockSpan(cut.time, transition.duration, viewport);
    if (x < x0 || x > x1) continue;
    const width = x1 - x0;
    let zone: TransitionZone;
    if (width < EDGE_PIXELS * 3) zone = x < timeToX(cut.time, viewport) ? "start" : "end";
    else zone = x <= x0 + EDGE_PIXELS ? "start" : x >= x1 - EDGE_PIXELS ? "end" : "body";
    return { cut, zone };
  }
  return null;
}

/**
 * The cut at an edge of `clip` (its end, or its start when a clip touches it from the left). A
 * click (no drag) on a trim zone next to a cut selects that cut.
 */
export function cutAtEdge<C extends TransitionClip>(
  tracks: readonly (Omit<TransitionTrack, "clips"> & { clips: readonly C[] })[],
  track: number,
  clip: ClipId,
  edge: "start" | "end",
): Cut<C> | null {
  const lane = tracks[track];
  if (!lane) return null;
  return (
    cutsOf(lane, track).find((cut) => (edge === "end" ? cut.left.id === clip : cut.right.id === clip)) ?? null
  );
}

/** The cut a dragged transition tile would land on: the nearest on the lane under the pointer. */
export function cutDropTarget<C extends TransitionClip>(
  x: number,
  y: number,
  tracks: readonly (Omit<TransitionTrack, "clips"> & { clips: readonly C[] })[],
  viewport: Viewport,
  trackHeight = TRACK_HEIGHT,
): Cut<C> | null {
  const index = trackAt(y, tracks.length, trackHeight);
  const track = index === null ? undefined : tracks[index];
  if (index === null || !track) return null;
  let best: Cut<C> | null = null;
  let distance = CUT_DROP_PIXELS;
  for (const cut of cutsOf(track, index)) {
    const d = Math.abs(timeToX(cut.time, viewport) - x);
    if (d <= distance) {
      best = cut;
      distance = d;
    }
  }
  return best;
}

/**
 * The duration while an edge of a transition is dragged by `dx` px: the window stays centred on
 * the cut, so each side moves by the drag and the whole duration by twice it. Whole frames, at
 * least `MIN_TRANSITION_FRAMES`; Rust clamps the maximum and snaps again.
 */
export function edgeDragDuration(
  edge: "start" | "end",
  base: Time,
  dx: number,
  flicksPerPixel: number,
  frame: Time,
): Time {
  const delta = 2 * dx * flicksPerPixel * (edge === "end" ? 1 : -1);
  const frames = Math.max(MIN_TRANSITION_FRAMES, Math.round((base + delta) / frame));
  return frames * frame;
}

/** "Apply to all cuts" (F2.25): the clip before every cut of the track that holds `clip`. */
export function applyToAllClips(tracks: readonly TransitionTrack[], clip: ClipId): ClipId[] {
  const index = tracks.findIndex((track) => track.clips.some((c) => c.id === clip));
  const track = tracks[index];
  return track ? cutsOf(track, index).map((cut) => cut.left.id) : [];
}
