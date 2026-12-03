/**
 * Inspector → Keyframes (F2.57, F2.59, F2.60; design `effects.md` §2): previous / next keyframe,
 * add or remove a keyframe at the playhead on the clip's properties, "Clear animation", and the
 * easing of the keyframes the user is working on: the diamonds selected on the timeline, or else
 * those at the playhead. Presets are one click each; the graph edits a custom curve.
 */
import { ChevronLeft, ChevronRight, Diamond, Eraser } from "lucide-react";
import { use } from "react";
import { useStore } from "zustand";

import { Button } from "@/components/ui/button";
import { BezierEditor } from "@/features/keyframes/BezierEditor";
import { EASING_PRESETS, easingKind, sharedEasing } from "@/features/keyframes/easing";
import {
  applyToggle,
  clearClipAnimation,
  jumpToKeyframe,
  setEasing,
} from "@/features/keyframes/keyframeActions";
import {
  adjacentKeyframe,
  clipKeyframeToggle,
  easingsOf,
  hasAnimation,
  marksAt,
  refsForMarks,
  timelineKeyTimes,
} from "@/features/keyframes/keyframes";
import { t } from "@/i18n";
import { cn } from "@/lib/utils";
import { keyframeSelectionStore } from "@/stores/keyframeSelectionStore";

import { AnimationContext } from "./animation";
import { FieldGroup } from "./fields";
import { anyLocked, type SectionProps } from "./sections";

const tk = t.keyframes;

export function KeyframesSection({ targets }: SectionProps) {
  const { time, frame } = use(AnimationContext);
  const selectedMarks = useStore(keyframeSelectionStore, (s) => s.marks);
  const clips = targets.map((item) => item.clip);
  const disabled = anyLocked(targets);
  const animated = clips.some(hasAnimation);

  const times = timelineKeyTimes(clips);
  const previous = adjacentKeyframe(times, time, -1, frame);
  const next = adjacentKeyframe(times, time, 1, frame);
  const toggle = clipKeyframeToggle(clips, time, frame);
  const onKeyframe = toggle.remove.length > 0;

  // The selected diamonds of these clips, or else the keyframes at the playhead.
  const ids = new Set(clips.map((clip) => clip.id));
  const selected = refsForMarks(
    clips,
    selectedMarks.filter((mark) => ids.has(mark.clip)),
  );
  const keys = selected.length > 0 ? selected : refsForMarks(clips, marksAt(clips, time, frame));
  const easing = sharedEasing(easingsOf(clips, keys));
  const kind = easing === null ? null : easingKind(easing);

  return (
    <>
      <div className="flex items-center gap-1">
        <Button
          size="icon-xs"
          variant="ghost"
          aria-label={tk.previous}
          title={tk.previous}
          disabled={previous === null}
          onClick={() => jumpToKeyframe(-1, clips)}
        >
          <ChevronLeft aria-hidden />
        </Button>
        <Button
          size="icon-xs"
          variant="ghost"
          aria-label={onKeyframe ? tk.removeHere : tk.addHere}
          title={onKeyframe ? tk.removeHere : tk.addHere}
          aria-pressed={onKeyframe}
          disabled={disabled || (!onKeyframe && toggle.add.length === 0)}
          className={cn(animated ? "text-primary" : "text-muted-foreground")}
          onClick={() => applyToggle(toggle)}
        >
          <Diamond aria-hidden className={cn(onKeyframe && "fill-current")} />
        </Button>
        <Button
          size="icon-xs"
          variant="ghost"
          aria-label={tk.next}
          title={tk.next}
          disabled={next === null}
          onClick={() => jumpToKeyframe(1, clips)}
        >
          <ChevronRight aria-hidden />
        </Button>
        <Button
          size="xs"
          variant="outline"
          className="ml-auto"
          disabled={disabled || !animated}
          onClick={() => clearClipAnimation(clips)}
        >
          <Eraser aria-hidden />
          {tk.clear}
        </Button>
      </div>
      {!animated && <p className="text-xs text-muted-foreground">{tk.hint}</p>}
      {animated &&
        (keys.length > 0 ? (
          <FieldGroup label={tk.easing.title}>
            <div role="group" aria-label={tk.easing.presets} className="grid grid-cols-3 gap-1">
              {EASING_PRESETS.map((preset) => (
                <Button
                  key={preset}
                  size="xs"
                  variant={kind === preset ? "secondary" : "outline"}
                  aria-pressed={kind === preset}
                  disabled={disabled}
                  onClick={() => setEasing(keys, preset)}
                >
                  {tk.easing.names[preset]}
                </Button>
              ))}
              {/* Not a button: a custom curve comes from the graph below. */}
              <span
                className={cn(
                  "flex h-6 items-center justify-center rounded-md border text-xs",
                  kind === "custom" ? "bg-secondary text-secondary-foreground" : "text-muted-foreground",
                )}
              >
                {tk.easing.names.custom}
              </span>
            </div>
            <BezierEditor easing={easing} disabled={disabled} onChange={(next) => setEasing(keys, next)} />
            <p className="text-xs text-muted-foreground">
              {easing === null ? tk.easing.mixed : tk.easing.applies(keys.length)}
            </p>
          </FieldGroup>
        ) : (
          <p className="text-xs text-muted-foreground">{tk.easing.none}</p>
        ))}
    </>
  );
}
