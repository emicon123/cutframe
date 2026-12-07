/**
 * Keyframes in the inspector (design `effects.md` §2, §6; task 0520): the playhead the sections
 * read (throttled: once per animation frame while paused or scrubbing, every ~100 ms while
 * playing, and not at all while nothing is animated), the values of animated properties from
 * `evaluateClip` (the UI never interpolates), and the keyframe diamond beside each animatable
 * property.
 */
import { Diamond } from "lucide-react";
import { createContext, use, useEffect, useRef, useState } from "react";
import { useStore } from "zustand";

import {
  type ClipId,
  type ClipValues,
  commands,
  type EditPhase,
  type PropertyValue,
  type Time,
  type VisualProps_Serialize,
  type VisualValues,
} from "@/bindings";
import { Button } from "@/components/ui/button";
import { applyToggle } from "@/features/keyframes/keyframeActions";
import {
  type AnimClip,
  type AnimKey,
  animKeyOf,
  editAt,
  hasAnimation,
  isAnimated,
  keyframeToggle,
  localKeyTime,
} from "@/features/keyframes/keyframes";
import {
  type ClipEvaluator,
  createClipEvaluator,
  createPlayheadThrottle,
} from "@/features/keyframes/throttle";
import { hasEffectAnimation } from "@/features/looks/looks";
import { t } from "@/i18n";
import { frameDuration } from "@/lib/time";
import { cn } from "@/lib/utils";
import { playheadStore } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";

import type { InspectorItem } from "./sections";

/** What the clip sections read about animation. */
export type AnimationState = {
  /** The playhead (throttled while something is animated). */
  time: Time;
  /** Flicks per project frame. */
  frame: number;
  /** `evaluateClip` results of the animated clips, by id. */
  values: ReadonlyMap<ClipId, ClipValues>;
};

const NO_VALUES: ReadonlyMap<ClipId, ClipValues> = new Map();

export const AnimationContext = createContext<AnimationState>({ time: 0, frame: 0, values: NO_VALUES });

/** The playhead at the throttled rate while `active`; `null` while not. */
function useThrottledPlayhead(active: boolean): Time | null {
  const [time, setTime] = useState<Time | null>(null);
  useEffect(() => {
    if (!active) return;
    const throttle = createPlayheadThrottle(setTime);
    throttle.push(playheadStore.getState().time, false);
    const unsubscribe = playheadStore.subscribe((s, prev) => {
      if (s.time !== prev.time || s.state !== prev.state) throttle.push(s.time, s.state === "playing");
    });
    return () => {
      unsubscribe();
      throttle.dispose();
    };
  }, [active]);
  return active ? time : null;
}

/** `evaluateClip` for the animated clips at `time`, again after every model change. */
function useClipValues(ids: readonly ClipId[], time: Time | null): ReadonlyMap<ClipId, ClipValues> {
  const revision = useProjectStore((s) => s.state?.revision ?? 0);
  const [values, setValues] = useState(NO_VALUES);
  const evaluator = useRef<ClipEvaluator | null>(null);
  useEffect(() => {
    const created = createClipEvaluator(
      (clip, at) => commands.evaluateClip(clip, at),
      (result) => setValues(result),
    );
    evaluator.current = created;
    return () => {
      created.dispose();
      evaluator.current = null;
    };
  }, []);
  const key = ids.join("\n");
  useEffect(() => {
    if (time === null || key === "") return;
    evaluator.current?.request({ clips: key.split("\n"), at: time, revision });
  }, [key, time, revision]);
  return time === null ? NO_VALUES : values;
}

/** The animation state for the selected `items` (provided once by the inspector shell). */
export function useAnimationState(items: readonly InspectorItem[], frameRate: { num: number; den: number }) {
  const frame = frameDuration(frameRate);
  const clips = items.map((item) => item.clip);
  // Clip properties or look parameters (task 0540) with keyframes: their values come from Rust.
  const animatedIds = clips
    .filter((clip) => hasAnimation(clip) || hasEffectAnimation(clip))
    .map((clip) => clip.id);
  const throttled = useThrottledPlayhead(animatedIds.length > 0);
  // Without animation only "is the playhead over a clip" matters (a diamond can add a keyframe
  // or not): re-render when that flips, never per frame.
  useStore(playheadStore, (s) => clips.some((clip) => localKeyTime(clip, s.time, frame) !== null));
  const time = throttled ?? playheadStore.getState().time;
  const values = useClipValues(animatedIds, animatedIds.length > 0 ? time : null);
  return { time, frame, values };
}

/**
 * `visual` with the evaluated value in place of `.value` for each keyframed property, so the
 * Transform fields show what is drawn at the playhead.
 */
export function displayVisual(
  visual: VisualProps_Serialize,
  values: VisualValues | null | undefined,
): VisualProps_Serialize {
  if (!values) return visual;
  const pick = <T,>(animated: { value: T; keyframes?: unknown[] }, value: T) =>
    animated.keyframes?.length ? { ...animated, value } : animated;
  return {
    ...visual,
    position: pick(visual.position, values.position),
    scale: pick(visual.scale, values.scale),
    rotation: pick(visual.rotation, values.rotation),
    opacity: pick(visual.opacity, values.opacity),
    crop: pick(visual.crop, values.crop),
  } as VisualProps_Serialize;
}

/** A clip's volume as shown: evaluated at the playhead when keyframed. */
export function displayVolume(clip: AnimClip, values: ClipValues | undefined): number {
  const own = clip.audio?.volume.value ?? 1;
  return isAnimated(clip, "volume") ? (values?.volume ?? own) : own;
}

/**
 * Sends a `setClipProperty` value for `items`: with the playhead as `at` when the property it
 * edits is keyframed on one of them (the edit writes the keyframe there), else `null`.
 */
export const propertySender =
  (items: readonly InspectorItem[]) =>
  (value: PropertyValue, phase: EditPhase): Promise<null> => {
    const key = animKeyOf(value.property);
    const clips = items.map((item) => item.clip);
    const at = key ? editAt(clips, key, playheadStore.getState().time) : null;
    return commands.setClipProperty(
      clips.map((clip) => clip.id),
      value,
      at,
      phase,
    );
  };

/** The keyframe state of `key` on `items` at the inspector's playhead. */
export function useKeyframeToggle(items: readonly InspectorItem[], key: AnimKey) {
  const { time, frame } = use(AnimationContext);
  return keyframeToggle(
    items.map((item) => item.clip),
    key,
    time,
    frame,
  );
}

export type KeyframeButtonProps = {
  items: readonly InspectorItem[];
  property: AnimKey;
  /** The property's name, e.g. "Position". */
  label: string;
  disabled?: boolean;
};

/**
 * The diamond beside a property (F2.53, F2.54, F2.57): hollow and dim without keyframes, hollow
 * and highlighted between keyframes, filled on a keyframe. A click adds a keyframe at the playhead
 * with the current value, or removes the one there.
 */
export function KeyframeButton({ items, property, label, disabled = false }: KeyframeButtonProps) {
  const toggle = useKeyframeToggle(items, property);
  const action = toggle.state === "on" ? t.keyframes.remove(label) : t.keyframes.add(label);
  return (
    <Button
      size="icon-xs"
      variant="ghost"
      aria-label={action}
      title={toggle.outside ? t.keyframes.outside : action}
      aria-pressed={toggle.state === "on"}
      data-state={toggle.state}
      disabled={disabled || toggle.disabled}
      className={cn(toggle.state === "static" ? "text-muted-foreground" : "text-primary")}
      onClick={() => applyToggle(toggle)}
    >
      <Diamond aria-hidden className={cn(toggle.state === "on" && "fill-current")} />
    </Button>
  );
}
