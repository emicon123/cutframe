/**
 * Inspector → Motion and noise (F3.35–F3.37, F3.42, design `retime-image-processing.md`): what shows
 * between two source frames, motion blur and noise reduction of clips of video files. Nothing is
 * measured first; the picture is made while it is drawn.
 */
import type { FrameInterpolation } from "@/bindings";
import { Button } from "@/components/ui/button";
import { t } from "@/i18n";
import { beginGesture } from "@/ipc/gesture";

import { propertySender } from "./animation";
import { ScaledSlider } from "./fields";
import { anyLocked, type InspectorItem, type SectionProps, shared } from "./sections";
import type { Scaled } from "./transformValues";

const tm = t.inspector.motion;
const CHOICES: readonly FrameInterpolation[] = ["off", "blend", "flow"];
const PERCENT: Scaled = { scale: 100, digits: 0, range: [0, 1] };

/** Clips of video files, and freeze frames of them (which have noise, but no motion). */
export const hasMotionEffects = (item: InspectorItem): boolean => {
  const { source, visual } = item.clip;
  const film = source.kind === "freeze" || (source.kind === "media" && source.loopLen == null);
  return visual != null && film && item.media?.kind === "video";
};

export function MotionSection({ targets }: SectionProps) {
  const disabled = anyLocked(targets);
  const send = propertySender(targets);
  const moving = targets.every((item) => item.clip.source.kind !== "freeze");
  const between = shared(targets, (item) => item.clip.visual?.frameFx?.interpolation ?? "off", "off");
  const blur = shared(targets, (item) => item.clip.visual?.frameFx?.motionBlur ?? 0, 0);
  const denoise = shared(targets, (item) => item.clip.visual?.frameFx?.denoise ?? 0, 0);

  return (
    <>
      {moving && (
        <>
          <div className="flex flex-col gap-1.5">
            <span>{tm.between}</span>
            <div role="group" aria-label={tm.between} className="flex gap-1">
              {CHOICES.map((choice) => {
                const active = !between.mixed && between.value === choice;
                return (
                  <Button
                    key={choice}
                    size="xs"
                    variant={active ? "secondary" : "outline"}
                    className="flex-1"
                    aria-pressed={active}
                    disabled={disabled}
                    data-testid={`motion-between-${choice}`}
                    onClick={() =>
                      void beginGesture((value: FrameInterpolation, phase) =>
                        send({ property: "frameInterpolation", value }, phase),
                      ).commit(choice)
                    }
                  >
                    {tm.choices[choice]}
                  </Button>
                );
              })}
            </div>
            <p className="text-xs text-muted-foreground" data-testid="motion-between-hint">
              {between.mixed ? t.inspector.mixed : tm.hints[between.value]}
            </p>
          </div>
          <ScaledSlider
            label={tm.blur}
            value={blur}
            disabled={disabled}
            scaled={PERCENT}
            unit={t.inspector.units.percent}
            send={(value, phase) => send({ property: "motionBlur", value }, phase)}
            testId="motion-blur"
          />
        </>
      )}
      <ScaledSlider
        label={tm.denoise}
        value={denoise}
        disabled={disabled}
        scaled={PERCENT}
        unit={t.inspector.units.percent}
        send={(value, phase) => send({ property: "videoDenoise", value }, phase)}
        testId="motion-denoise"
      />
    </>
  );
}
