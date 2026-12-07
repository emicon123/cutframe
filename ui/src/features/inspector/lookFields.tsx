/**
 * Controls shared by the Filter and Adjust tabs (task 0540): the catalog lookup, a look
 * parameter's slider (an ADR-0006 gesture with the playhead as `at`) and its keyframe diamond
 * (`AnimTarget::Effect`). Values come from the model, or from `evaluateClip` when keyframed.
 */
import { Diamond, Eye, EyeOff } from "lucide-react";
import { use, useEffect } from "react";
import { useShallow } from "zustand/react/shallow";

import type { EffectInfo_Serialize, EffectInstanceView_Serialize } from "@/bindings";
import { Button } from "@/components/ui/button";
import { applyToggle } from "@/features/keyframes/keyframeActions";
import { useLibraryStore } from "@/features/library/libraryStore";
import { setLookEnabled } from "@/features/looks/lookActions";
import {
  displayMix,
  displayParam,
  effectKeyframeToggle,
  formatScaled,
  instanceValues,
  type KindMap,
  kindMap,
  type LookKind,
  lookOf,
  MIX_PARAM,
  parseScaled,
  type SliderScale,
} from "@/features/looks/looks";
import { t } from "@/i18n";
import type { GestureSender } from "@/ipc/gesture";
import { cn } from "@/lib/utils";

import { AnimationContext } from "./animation";
import { SliderField } from "./fields";
import type { InspectorItem } from "./sections";

/** The effect catalog (loaded on first use) and its id → kind map. */
export function useLookCatalog(): { effects: EffectInfo_Serialize[] | null; kinds: KindMap } {
  const { effects, load } = useLibraryStore(useShallow((s) => ({ effects: s.effects, load: s.load })));
  useEffect(() => {
    void load();
  }, [load]);
  return { effects, kinds: kindMap(effects) };
}

/** The diamond of a look parameter (`mix` or an `adjust` parameter id) on `targets`. */
export function LookKeyframeButton({
  targets,
  kind,
  kinds,
  param,
  label,
  disabled = false,
}: {
  targets: readonly InspectorItem[];
  kind: LookKind;
  kinds: KindMap;
  param: string;
  label: string;
  disabled?: boolean;
}) {
  const { time, frame } = use(AnimationContext);
  const toggle = effectKeyframeToggle(
    targets.map((item) => item.clip),
    (clip) => lookOf(clip, kind, kinds),
    param,
    time,
    frame,
  );
  const action = toggle.state === "on" ? t.keyframes.remove(label) : t.keyframes.add(label);
  return (
    <Button
      size="icon-xs"
      variant="ghost"
      aria-label={action}
      title={toggle.outside ? t.keyframes.outside : action}
      aria-pressed={toggle.state === "on"}
      data-state={toggle.state}
      data-testid={`look-keyframe-${param}`}
      disabled={disabled || toggle.disabled}
      className={cn(toggle.state === "static" ? "text-muted-foreground" : "text-primary")}
      onClick={() => applyToggle(toggle)}
    >
      <Diamond aria-hidden className={cn(toggle.state === "on" && "fill-current")} />
    </Button>
  );
}

export type LookSliderProps = {
  targets: readonly InspectorItem[];
  kind: LookKind;
  kinds: KindMap;
  /** `mix` (a filter's intensity) or an `adjust` parameter. */
  param: { id: string; default: EffectInfo_Serialize["params"][number]["default"] };
  label: string;
  scale: SliderScale;
  disabled: boolean;
  send: GestureSender<number>;
  testId: string;
};

/** One look parameter: slider, number field and keyframe diamond. */
export function LookSlider({
  targets,
  kind,
  kinds,
  param,
  label,
  scale,
  disabled,
  send,
  testId,
}: LookSliderProps) {
  const { values, time, frame } = use(AnimationContext);
  const shown = (item: InspectorItem) => {
    const instance = lookOf(item.clip, kind, kinds);
    const evaluated = instance ? instanceValues(values.get(item.clip.id), instance) : undefined;
    return param.id === MIX_PARAM
      ? displayMix(instance, evaluated)
      : displayParam(instance, param, evaluated);
  };
  const [first] = targets;
  const value = first ? shown(first) : 0;
  const mixed = targets.some((item) => shown(item) !== value);
  // An animated parameter can only change where the playhead is over the clip (`at` must be inside).
  const outside = effectKeyframeToggle(
    targets.map((item) => item.clip),
    (clip) => lookOf(clip, kind, kinds),
    param.id,
    time,
    frame,
  ).outside;
  return (
    <SliderField
      label={label}
      value={value}
      mixed={mixed}
      disabled={disabled || outside}
      min={scale.min}
      max={scale.max}
      step={scale.step}
      toSlider={(model) => model * scale.factor}
      fromSlider={(position) => position / scale.factor}
      format={(model) => formatScaled(model, scale)}
      parse={(text) => parseScaled(text, scale)}
      unit={scale.factor === 100 ? t.inspector.units.percent : ""}
      actions={
        <LookKeyframeButton
          targets={targets}
          kind={kind}
          kinds={kinds}
          param={param.id}
          label={label}
          disabled={disabled}
        />
      }
      send={send}
      testId={testId}
    />
  );
}

/** The eye toggle of the clips' filter or `adjust` (shown once an instance exists). */
export function LookEnabledButton({
  instances,
  ids,
  kind,
  disabled,
}: {
  instances: readonly EffectInstanceView_Serialize[];
  ids: readonly string[];
  kind: LookKind;
  disabled: boolean;
}) {
  if (instances.length === 0) return null;
  const enabled = instances.every((instance) => instance.enabled);
  const texts = kind === "filter" ? t.inspector.filter : t.inspector.adjust;
  const label = enabled ? texts.turnOff : texts.turnOn;
  const Icon = enabled ? Eye : EyeOff;
  return (
    <Button
      size="icon-xs"
      variant="ghost"
      aria-label={label}
      title={label}
      aria-pressed={!enabled}
      data-testid={`inspector-${kind}-enabled`}
      disabled={disabled}
      onClick={() => setLookEnabled(ids, kind, !enabled)}
    >
      <Icon aria-hidden />
    </Button>
  );
}
