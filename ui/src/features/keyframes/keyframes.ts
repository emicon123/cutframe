/**
 * Keyframe UI logic (design `effects.md` §2, task 0520): which properties animate, the state of a
 * property's keyframe diamond at the playhead, the targets a toggle sends, keyframe navigation and
 * the diamonds drawn on a timeline clip. Pure; Rust owns the keyframes and evaluates them (the UI
 * never interpolates). The playhead is matched to keyframes the way `toggleKeyframe` does
 * (`keyframe_time` in `app-core`): quantised down to its project frame, relative to the clip start.
 */
import type {
  AnimRef,
  AnimTarget,
  AudioProps,
  ClipId,
  ClipPropertyKey,
  Easing,
  KeyframeRef,
  PropertyValue,
  Time,
  VisualProps,
} from "@/bindings";

/** The animatable clip properties (`AnimTarget::Clip`), in inspector order. */
export const ANIM_KEYS = [
  "position",
  "scale",
  "rotation",
  "opacity",
  "crop",
  "volume",
] as const satisfies readonly ClipPropertyKey[];

export type AnimKey = (typeof ANIM_KEYS)[number];

/** The properties a keyframe toggle adds on a clip with no animation yet: the transform. */
export const DEFAULT_VISUAL_KEYS: readonly AnimKey[] = ["position", "scale", "rotation", "opacity"];

/** What the keyframe logic needs of a clip. */
export type AnimClip = {
  id: ClipId;
  start: Time;
  duration: Time;
  visual?: VisualProps | null;
  audio?: AudioProps | null;
};

type AnyKeyframe = { time: Time; easing: Easing };
type AnyAnimated = { keyframes?: readonly AnyKeyframe[] };

/** The animated property `key` of `clip`; `null` when the clip does not have it. */
export function animatedOf(clip: AnimClip, key: AnimKey): AnyAnimated | null {
  if (key === "volume") return clip.audio?.volume ?? null;
  return clip.visual?.[key] ?? null;
}

export function keyframesOf(clip: AnimClip, key: AnimKey): readonly AnyKeyframe[] {
  return animatedOf(clip, key)?.keyframes ?? [];
}

export const isAnimated = (clip: AnimClip, key: AnimKey): boolean => keyframesOf(clip, key).length > 0;

/** Any property of `clip` has keyframes. */
export const hasAnimation = (clip: AnimClip): boolean => ANIM_KEYS.some((key) => isAnimated(clip, key));

/** The start of the project frame that contains `time` (`frame` flicks per frame). */
export function frameStart(time: Time, frame: number): Time {
  return frame > 0 ? Math.floor(time / frame) * frame : time;
}

/**
 * The clip-local keyframe time a command writes for the playhead `at`: `at` quantised down to its
 * frame, never before the clip start, minus the start. `null` when `at` is outside the clip (the
 * end is inside, as in Rust).
 */
export function localKeyTime(
  clip: Pick<AnimClip, "start" | "duration">,
  at: Time,
  frame: number,
): Time | null {
  if (at < clip.start || at > clip.start + clip.duration) return null;
  return Math.max(frameStart(at, frame), clip.start) - clip.start;
}

export const animRef = (clip: ClipId, property: AnimKey): AnimRef => ({
  clip,
  target: { kind: "clip", property },
});

export const keyframeRef = (clip: ClipId, property: AnimKey, time: Time): KeyframeRef => ({
  clip,
  target: { kind: "clip", property },
  time,
});

/**
 * The diamond beside a property: `static` (no keyframes), `between` (animated, the playhead is not
 * on a keyframe) or `on` (a keyframe at the playhead).
 */
export type DiamondState = "static" | "between" | "on";

export type KeyframeToggle = {
  state: DiamondState;
  /** The clips with the property: some have keyframes (values come from `evaluateClip`). */
  animated: boolean;
  /** No clip with the property contains the playhead: nothing to toggle. */
  disabled: boolean;
  /**
   * An animated clip does not contain the playhead: an edit there would fail (`at` outside the
   * clip), so the property's fields are read-only until the playhead is over the clip.
   */
  outside: boolean;
  /** What a click sends: the keyframes at the playhead to remove, or the targets to add one. */
  remove: KeyframeRef[];
  add: AnimRef[];
};

/**
 * The diamond of property `key` for the selected `clips` at the playhead `at`. On a selection,
 * the diamond is `on` when any clip has a keyframe there; a click then removes those keyframes,
 * otherwise it adds one on every clip that contains the playhead (`toggleKeyframe`).
 */
export function keyframeToggle(
  clips: readonly AnimClip[],
  key: AnimKey,
  at: Time,
  frame: number,
): KeyframeToggle {
  const remove: KeyframeRef[] = [];
  const add: AnimRef[] = [];
  let animated = false;
  let outside = false;
  for (const clip of clips) {
    if (!animatedOf(clip, key)) continue;
    const keys = keyframesOf(clip, key);
    const local = localKeyTime(clip, at, frame);
    if (keys.length > 0) {
      animated = true;
      if (local === null) outside = true;
    }
    if (local === null) continue;
    if (keys.some((k) => k.time === local)) remove.push(keyframeRef(clip.id, key, local));
    else add.push(animRef(clip.id, key));
  }
  return {
    state: remove.length > 0 ? "on" : animated ? "between" : "static",
    animated,
    disabled: remove.length === 0 && add.length === 0,
    outside,
    remove,
    add: remove.length > 0 ? [] : add,
  };
}

/**
 * The "add / remove keyframe" toggle for whole clips (inspector button, `Alt+K`): removes every
 * keyframe at the playhead if there is one; otherwise adds one to every animated property of each
 * clip under the playhead, or to the transform (volume for a clip without a picture) of a clip
 * with no animation yet.
 */
export function clipKeyframeToggle(
  clips: readonly AnimClip[],
  at: Time,
  frame: number,
): { remove: KeyframeRef[]; add: AnimRef[] } {
  const remove: KeyframeRef[] = [];
  const add: AnimRef[] = [];
  for (const clip of clips) {
    const local = localKeyTime(clip, at, frame);
    if (local === null) continue;
    for (const key of ANIM_KEYS) {
      if (keyframesOf(clip, key).some((k) => k.time === local)) remove.push(keyframeRef(clip.id, key, local));
    }
    const animatedKeys = ANIM_KEYS.filter((key) => isAnimated(clip, key));
    const keys: readonly AnimKey[] =
      animatedKeys.length > 0 ? animatedKeys : clip.visual ? DEFAULT_VISUAL_KEYS : ["volume"];
    for (const key of keys) if (animatedOf(clip, key)) add.push(animRef(clip.id, key));
  }
  return remove.length > 0 ? { remove, add: [] } : { remove: [], add };
}

/**
 * The `at` an inspector edit of `key` sends: the playhead when a clip with the property is
 * animated (the edit writes the keyframe there), otherwise `null` (the static value).
 */
export function editAt(clips: readonly AnimClip[], key: AnimKey, playhead: Time): Time | null {
  return clips.some((clip) => isAnimated(clip, key)) ? playhead : null;
}

/** The animatable property a `setClipProperty` value edits; `null` for the others (flip, fit, fades). */
export function animKeyOf(property: PropertyValue["property"]): AnimKey | null {
  switch (property) {
    case "position":
    case "positionX":
    case "positionY":
      return "position";
    case "scale":
    case "scaleX":
    case "scaleY":
    case "scaleXKeepRatio":
    case "scaleYKeepRatio":
      return "scale";
    case "rotation":
    case "rotateBy":
      return "rotation";
    case "opacity":
      return "opacity";
    case "crop":
    case "cropLeft":
    case "cropTop":
    case "cropRight":
    case "cropBottom":
      return "crop";
    case "volume":
      return "volume";
    default:
      return null;
  }
}

// ── Navigation ────────────────────────────────────────────────────────────────────────────────

/** The clip-local times of all of `clip`'s keyframes, any property, sorted and unique. */
export function clipKeyTimes(clip: AnimClip): Time[] {
  const times = new Set<Time>();
  for (const key of ANIM_KEYS) for (const k of keyframesOf(clip, key)) times.add(k.time);
  return [...times].sort((a, b) => a - b);
}

/** The timeline times of the keyframes of `clips`, sorted and unique. */
export function timelineKeyTimes(clips: readonly AnimClip[]): Time[] {
  const times = new Set<Time>();
  for (const clip of clips) for (const time of clipKeyTimes(clip)) times.add(clip.start + time);
  return [...times].sort((a, b) => a - b);
}

/**
 * The keyframe before (`-1`) or after (`1`) the playhead's frame, from sorted timeline `times`;
 * `null` when there is none. A keyframe in the playhead's own frame is neither.
 */
export function adjacentKeyframe(
  times: readonly Time[],
  playhead: Time,
  direction: -1 | 1,
  frame: number,
): Time | null {
  const current = frameStart(playhead, frame);
  if (direction < 0) {
    for (let i = times.length - 1; i >= 0; i--) {
      const time = times[i];
      if (time !== undefined && frameStart(time, frame) < current) return time;
    }
    return null;
  }
  return times.find((time) => frameStart(time, frame) > current) ?? null;
}

// ── Keyframes by time (timeline diamonds, easing targets) ────────────────────────────────────

/** One diamond on the timeline: every keyframe of one clip at one clip-local time. */
export type KeyMark = { clip: ClipId; time: Time };

export const sameMark = (a: KeyMark, b: KeyMark): boolean => a.clip === b.clip && a.time === b.time;

/** The keyframes behind `marks`: every property of the mark's clip with a keyframe at its time. */
export function refsForMarks(clips: readonly AnimClip[], marks: readonly KeyMark[]): KeyframeRef[] {
  const byId = new Map(clips.map((clip) => [clip.id, clip]));
  const refs: KeyframeRef[] = [];
  for (const mark of marks) {
    const clip = byId.get(mark.clip);
    if (!clip) continue;
    for (const key of ANIM_KEYS)
      if (keyframesOf(clip, key).some((k) => k.time === mark.time))
        refs.push(keyframeRef(clip.id, key, mark.time));
  }
  return refs;
}

/** The marks of `clips` at the playhead (one per clip with a keyframe in the playhead's frame). */
export function marksAt(clips: readonly AnimClip[], at: Time, frame: number): KeyMark[] {
  return clips.flatMap((clip) => {
    const local = localKeyTime(clip, at, frame);
    return local !== null && clipKeyTimes(clip).includes(local) ? [{ clip: clip.id, time: local }] : [];
  });
}

/** The clip property `target` names; `null` for an effect parameter. */
export function targetProperty(target: AnimTarget): ClipPropertyKey | null {
  return target.kind === "clip" ? target.property : null;
}

/** The easing of each keyframe `refs` names, in order (missing keyframes are skipped). */
export function easingsOf(clips: readonly AnimClip[], refs: readonly KeyframeRef[]): Easing[] {
  const byId = new Map(clips.map((clip) => [clip.id, clip]));
  return refs.flatMap((ref) => {
    const clip = byId.get(ref.clip);
    const property = targetProperty(ref.target);
    const key = clip && property && keyframesOf(clip, property as AnimKey).find((k) => k.time === ref.time);
    return key ? [key.easing] : [];
  });
}

/** The animated properties of `clips`, as `clearAnimation` targets. */
export function animatedTargets(clips: readonly AnimClip[]): AnimRef[] {
  return clips.flatMap((clip) =>
    ANIM_KEYS.filter((key) => isAnimated(clip, key)).map((key) => animRef(clip.id, key)),
  );
}
