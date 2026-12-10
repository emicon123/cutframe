/**
 * A number parameter of a single-instance package (mask, chroma key; task 0560): slider, number
 * field and keyframe diamond (`AnimTarget::Effect`), like the Adjust tab's sliders. Values come
 * from the model, or from `evaluateClip` when keyframed.
 */
import { Diamond } from "lucide-react";
import { use } from "react";

import type { EffectInstanceView_Serialize, ParamInfo_Serialize } from "@/bindings";
import { Button } from "@/components/ui/button";
import { instanceOf } from "@/features/compositing/mask";
import { packageParamSender } from "@/features/compositing/compositingActions";
import { applyToggle } from "@/features/keyframes/keyframeActions";
import {
  displayParam,
  effectKeyframeToggle,
  formatScaled,
  instanceValues,
  type LookClip,
  parseScaled,
  type SliderScale,
} from "@/features/looks/looks";
import { t } from "@/i18n";
import { cn } from "@/lib/utils";

import { AnimationContext } from "./animation";
import { SliderField } from "./fields";
import type { InspectorItem } from "./sections";

export type PackageSliderProps = {
  targets: readonly InspectorItem[];
  /** The package id (one instance per clip). */
  effect: string;
  param: Pick<ParamInfo_Serialize, "id" | "default">;
  label: string;
  scale: SliderScale;
  /** The unit shown after the number. */
  unit: string;
  disabled: boolean;
  testId: string;
};

export function PackageSlider({
  targets,
  effect,
  param,
  label,
  scale,
  unit,
  disabled,
  testId,
}: PackageSliderProps) {
  const { values, time, frame } = use(AnimationContext);
  const pick = (clip: Pick<LookClip, "effects">): EffectInstanceView_Serialize | null =>
    instanceOf(clip, effect);
  const shown = (item: InspectorItem) => {
    const instance = pick(item.clip);
    const evaluated = instance ? instanceValues(values.get(item.clip.id), instance) : undefined;
    return displayParam(instance, param, evaluated);
  };
  const [first] = targets;
  const value = first ? shown(first) : 0;
  const mixed = targets.some((item) => shown(item) !== value);
  const toggle = effectKeyframeToggle(
    targets.map((item) => item.clip),
    pick,
    param.id,
    time,
    frame,
  );
  const action = toggle.state === "on" ? t.keyframes.remove(label) : t.keyframes.add(label);
  const ids = targets.map((item) => item.clip.id);
  const send = packageParamSender(ids, effect, param.id);
  return (
    <SliderField
      label={label}
      value={value}
      mixed={mixed}
      disabled={disabled || toggle.outside}
      min={scale.min}
      max={scale.max}
      step={scale.step}
      toSlider={(model) => model * scale.factor}
      fromSlider={(position) => position / scale.factor}
      format={(model) => formatScaled(model, scale)}
      parse={(text) => parseScaled(text, scale)}
      unit={unit}
      actions={
        <Button
          size="icon-xs"
          variant="ghost"
          aria-label={action}
          title={toggle.outside ? t.keyframes.outside : action}
          aria-pressed={toggle.state === "on"}
          data-state={toggle.state}
          data-testid={`${testId}-keyframe`}
          disabled={disabled || toggle.disabled}
          className={cn(toggle.state === "static" ? "text-muted-foreground" : "text-primary")}
          onClick={() => applyToggle(toggle)}
        >
          <Diamond aria-hidden className={cn(toggle.state === "on" && "fill-current")} />
        </Button>
      }
      send={(model, phase) => send(model, phase)}
      testId={testId}
    />
  );
}
