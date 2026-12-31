/**
 * Inspector → Effects (F2.38-F2.43, task 0570; design `effects.md` §2, §7): the clip's effect
 * stack, first to last. "Add effect" appends a package; each row has the eye toggle, move up /
 * down, remove and its settings: intensity and the package's parameters with widgets from the
 * manifest, keyframe diamonds on the animatable ones. Filters, `adjust`, the mask and the chroma
 * key are in the same list in the model but have their own tabs. Blur faces (F3.39) and the
 * tracked objects (F3.38) sit on top, with removing one from the video (F4.03) and upscaling (F4.05); a row whose package has a point can follow a tracked object.
 */
import { ChevronDown, ChevronRight, ChevronUp, Diamond, Eye, EyeOff, Trash2 } from "lucide-react";
import { use, useState } from "react";

import type {
  EffectInstanceRef,
  EffectInstanceView_Serialize,
  ParamInfo_Serialize,
  TrackedRegionView,
} from "@/bindings";
import { Button } from "@/components/ui/button";
import { NativeSelect } from "@/components/ui/native-select";
import {
  applyEffect,
  commitEffectParam,
  effectParamSender,
  moveEffect,
  removeEffect,
  resetEffect,
  setEffectOn,
} from "@/features/effects/effectActions";
import {
  addableEffects,
  asPoint,
  catalogOf,
  moveTarget,
  shownParam,
  STACK_KIND,
  stackEntries,
  type StackEntry,
  withAxis,
} from "@/features/effects/effectStack";
import { applyToggle } from "@/features/keyframes/keyframeActions";
import { regionLabel } from "@/features/tracking/regionName";
import { attachTrackedObject } from "@/features/tracking/trackingActions";
import { categoriesOf, localized } from "@/features/library/effects";
import {
  displayMix,
  effectKeyframeToggle,
  formatScaled,
  instanceValues,
  type LookClip,
  MIX_PARAM,
  MIX_SCALE,
  parseScaled,
  type SliderScale,
  sliderScale,
} from "@/features/looks/looks";
import { locale, t } from "@/i18n";
import type { GestureSender } from "@/ipc/gesture";
import { cn } from "@/lib/utils";

import { AnimationContext } from "./animation";
import { FaceBlurRow } from "./FaceBlurRow";
import { CheckField, ColorField, SliderField } from "./fields";
import { categoryText } from "./FilterSection";
import { useLookCatalog } from "./lookFields";
import { RemovalSection } from "./RemovalSection";
import { anyLocked, type InspectorItem, type SectionProps } from "./sections";
import { TrackedObjectsSection } from "./TrackedObjectsSection";
import { UpscaleSection } from "./UpscaleSection";

const te = t.inspector.effects;

const POINT_SCALE: SliderScale = { min: 0, max: 100, step: 1, factor: 100 };

export function EffectsSection({ targets, project }: SectionProps) {
  const { effects } = useLookCatalog();
  const [item] = targets;
  if (!item) return null;
  const catalog = catalogOf(effects);
  const disabled = anyLocked(targets);
  const entries = stackEntries(item.clip, catalog);
  return (
    <>
      <FaceBlurRow item={item} regions={project.trackedRegions} />
      <TrackedObjectsSection item={item} regions={project.trackedRegions} />
      <RemovalSection item={item} regions={project.trackedRegions} />
      <UpscaleSection item={item} />
      <AddEffect clip={item.clip.id} effects={effects} disabled={disabled} />
      {entries.length === 0 ? (
        <p className="text-xs text-muted-foreground" data-testid="inspector-effects-empty">
          {te.empty}
        </p>
      ) : (
        <ul className="flex flex-col gap-1.5" data-testid="inspector-effects-stack">
          {entries.map((entry, row) => (
            <EffectRow
              key={entry.instance.id}
              item={item}
              entries={entries}
              row={row}
              regions={project.trackedRegions}
              disabled={disabled}
            />
          ))}
        </ul>
      )}
      {entries.length > 1 && <p className="text-2xs text-muted-foreground">{te.order}</p>}
    </>
  );
}

/** The "Add effect" menu: listed effect packages grouped by category. */
function AddEffect({
  clip,
  effects,
  disabled,
}: {
  clip: string;
  effects: Parameters<typeof addableEffects>[0];
  disabled: boolean;
}) {
  const addable = addableEffects(effects);
  const categories = categoriesOf(addable, STACK_KIND);
  return (
    <NativeSelect
      aria-label={te.add}
      className="h-7 w-full px-2 text-xs"
      value=""
      disabled={disabled || addable.length === 0}
      data-testid="inspector-effects-add"
      onChange={(event) => {
        if (event.target.value) void applyEffect([clip], event.target.value);
      }}
    >
      <option value="">{te.addPlaceholder}</option>
      {categories.map((category) => (
        <optgroup key={category} label={categoryText(category)}>
          {addable
            .filter((effect) => effect.category === category)
            .map((effect) => (
              <option key={effect.id} value={effect.id}>
                {localized(effect.name, locale)}
              </option>
            ))}
        </optgroup>
      ))}
    </NativeSelect>
  );
}

function EffectRow({
  item,
  entries,
  row,
  regions,
  disabled,
}: {
  item: InspectorItem;
  entries: readonly StackEntry[];
  row: number;
  regions: readonly TrackedRegionView[];
  disabled: boolean;
}) {
  const entry = entries[row];
  // Retouch effects have a section of their own; here they only take part in the order.
  const retouch = entry?.info?.category === "retouch";
  const [open, setOpen] = useState(!retouch);
  if (!entry) return null;
  const { instance, info } = entry;
  const ref: EffectInstanceRef = { clip: item.clip.id, effect: instance.id };
  const effectName = info ? localized(info.name, locale) : instance.effect.id;
  // A blur made from a tracked object or a found face says whose it is.
  const region = regions.find((r) => r.id === instance.region);
  const name = region ? `${regionLabel(region)} · ${effectName}` : effectName;
  const up = moveTarget(entries, row, -1);
  const down = moveTarget(entries, row, 1);
  const testId = `inspector-effect-${row}`;
  return (
    <li
      className={cn("flex flex-col gap-2 rounded-md border p-2", !instance.enabled && "opacity-60")}
      data-testid={testId}
      data-effect={instance.effect.id}
    >
      <div className="flex items-center gap-0.5">
        <Button
          size="icon-xs"
          variant="ghost"
          aria-label={open ? te.collapse(name) : te.expand(name)}
          aria-expanded={open}
          disabled={!info}
          onClick={() => setOpen(!open)}
        >
          {open && info ? <ChevronDown aria-hidden /> : <ChevronRight aria-hidden />}
        </Button>
        <span className="min-w-0 flex-1 truncate text-xs font-medium" title={name}>
          {name}
        </span>
        <Button
          size="icon-xs"
          variant="ghost"
          aria-label={instance.enabled ? te.turnOff(name) : te.turnOn(name)}
          title={instance.enabled ? te.turnOff(name) : te.turnOn(name)}
          aria-pressed={!instance.enabled}
          disabled={disabled}
          data-testid={`${testId}-enabled`}
          onClick={() => setEffectOn(ref, !instance.enabled)}
        >
          {instance.enabled ? <Eye aria-hidden /> : <EyeOff aria-hidden />}
        </Button>
        <Button
          size="icon-xs"
          variant="ghost"
          aria-label={te.moveUp(name)}
          title={te.moveUp(name)}
          disabled={disabled || up === null}
          data-testid={`${testId}-up`}
          onClick={() => up !== null && moveEffect(ref, up)}
        >
          <ChevronUp aria-hidden />
        </Button>
        <Button
          size="icon-xs"
          variant="ghost"
          aria-label={te.moveDown(name)}
          title={te.moveDown(name)}
          disabled={disabled || down === null}
          data-testid={`${testId}-down`}
          onClick={() => down !== null && moveEffect(ref, down)}
        >
          <ChevronDown aria-hidden />
        </Button>
        <Button
          size="icon-xs"
          variant="ghost"
          aria-label={te.remove(name)}
          title={te.remove(name)}
          disabled={disabled}
          data-testid={`${testId}-remove`}
          onClick={() => removeEffect(ref)}
        >
          <Trash2 aria-hidden />
        </Button>
      </div>
      {(instance.missing || !info) && <p className="text-xs text-muted-foreground">{te.missing}</p>}
      {open && info && !instance.missing && (
        <div className="flex flex-col gap-2">
          {!retouch && (
            <NumberParam
              item={item}
              instance={instance}
              reference={ref}
              param={{ id: MIX_PARAM, default: 1, animatable: true }}
              label={te.intensity}
              scale={MIX_SCALE}
              unit={t.inspector.units.percent}
              disabled={disabled}
              testId={`${testId}-mix`}
            />
          )}
          {info.params.map((param) => (
            <ParamControl
              key={param.id}
              item={item}
              instance={instance}
              reference={ref}
              param={param}
              disabled={disabled}
              testId={`${testId}-param-${param.id}`}
            />
          ))}
          {info.params.some((param) => param.spec.type === "point") && (
            <FollowObjectSelect item={item} reference={ref} regions={regions} disabled={disabled} />
          )}
          <div>
            <Button
              variant="outline"
              size="xs"
              disabled={disabled}
              data-testid={`${testId}-reset`}
              onClick={() => resetEffect(ref)}
            >
              {te.reset}
            </Button>
          </div>
        </div>
      )}
    </li>
  );
}

/**
 * "Follow tracked object" (task 0766): keys the effect's point (and size for a blur or mask) to
 * one of the clip's tracked objects. Picking an object applies it at once, like "Add effect".
 */
export function FollowObjectSelect({
  item,
  reference,
  regions,
  disabled,
}: {
  item: InspectorItem;
  reference: EffectInstanceRef;
  regions: readonly TrackedRegionView[];
  disabled: boolean;
}) {
  const byId = new Map(regions.map((region) => [region.id, region]));
  const own = item.clip.trackedRegions.flatMap((id) => byId.get(id) ?? []);
  if (own.length === 0) return null;
  const tt = t.inspector.tracking;
  return (
    <NativeSelect
      aria-label={tt.followEffect}
      className="h-7 w-full px-2 text-xs"
      value=""
      disabled={disabled}
      data-testid="effect-follow-object"
      onChange={(event) => {
        if (event.target.value) attachTrackedObject(reference, event.target.value);
      }}
    >
      <option value="">{tt.followEffectPlaceholder}</option>
      {own.map((region) => (
        <option key={region.id} value={region.id} data-testid={`effect-follow-object-${region.id}`}>
          {regionLabel(region)}
        </option>
      ))}
    </NativeSelect>
  );
}

type ParamProps = {
  item: InspectorItem;
  instance: EffectInstanceView_Serialize;
  reference: EffectInstanceRef;
  param: ParamInfo_Serialize;
  disabled: boolean;
  testId: string;
};

const unitOf = (param: Pick<ParamInfo_Serialize, "unit">): string =>
  param.unit === "percent"
    ? t.inspector.units.percent
    : param.unit === "degrees"
      ? t.inspector.units.degrees
      : "";

/** One parameter with the widget its manifest type asks for. */
function ParamControl({ item, instance, reference, param, disabled, testId }: ParamProps) {
  const { values } = use(AnimationContext);
  const label = localized(param.name, locale);
  const value = shownParam(instance, param, instanceValues(values.get(item.clip.id), instance));
  const { spec } = param;
  switch (spec.type) {
    case "float":
      return (
        <NumberParam
          item={item}
          instance={instance}
          reference={reference}
          param={param}
          label={label}
          scale={sliderScale(param)}
          unit={unitOf(param)}
          disabled={disabled}
          testId={testId}
        />
      );
    case "int":
      return (
        <NumberParam
          item={item}
          instance={instance}
          reference={reference}
          param={param}
          label={label}
          scale={{ min: spec.min, max: spec.max, step: 1, factor: 1 }}
          integer
          unit=""
          disabled={disabled}
          testId={testId}
        />
      );
    case "bool":
      return (
        <CheckField
          label={label}
          checked={value === true}
          disabled={disabled}
          onChange={(checked) => commitEffectParam(reference, param.id, checked)}
        />
      );
    case "choice":
      return (
        <label className="flex items-center justify-between gap-2">
          <span className="text-xs text-muted-foreground">{label}</span>
          <NativeSelect
            className="h-7 w-auto min-w-0 flex-1 px-2 text-xs"
            value={typeof value === "string" ? value : ""}
            disabled={disabled}
            data-testid={testId}
            onChange={(event) => commitEffectParam(reference, param.id, event.target.value)}
          >
            {spec.options.map((option) => (
              <option key={option.id} value={option.id}>
                {localized(option.name, locale)}
              </option>
            ))}
          </NativeSelect>
        </label>
      );
    case "color":
      return (
        <div className="flex flex-col gap-1.5">
          <span className="text-xs text-muted-foreground">{label}</span>
          <ColorField
            label={label}
            hexLabel={t.inspector.transition.colorHex(label)}
            color={typeof value === "string" ? value : "#000000ff"}
            disabled={disabled}
            send={effectParamSender(reference, param.id)}
            testId={testId}
          />
        </div>
      );
    case "point": {
      const point = asPoint(value, param.default);
      return (
        <>
          {(["x", "y"] as const).map((axis) => (
            <NumberParam
              key={axis}
              item={item}
              instance={instance}
              reference={reference}
              param={param}
              label={axis === "x" ? te.pointX(label) : te.pointY(label)}
              scale={POINT_SCALE}
              unit={t.inspector.units.percent}
              shown={(axis === "x" ? point.x : point.y) ?? 0.5}
              send={(n, phase) => effectParamSender(reference, param.id)(withAxis(point, axis, n), phase)}
              disabled={disabled}
              testId={`${testId}-${axis}`}
            />
          ))}
        </>
      );
    }
    default:
      return null;
  }
}

/**
 * A number (intensity, a `float` or `int` parameter, or one axis of a point): slider, number
 * field and, for animatable parameters, the keyframe diamond (`AnimTarget::Effect`).
 */
function NumberParam({
  item,
  instance,
  reference,
  param,
  label,
  scale,
  unit,
  integer = false,
  shown,
  send,
  disabled,
  testId,
}: {
  item: InspectorItem;
  instance: EffectInstanceView_Serialize;
  reference: EffectInstanceRef;
  param: Pick<ParamInfo_Serialize, "id" | "default" | "animatable">;
  label: string;
  scale: SliderScale;
  unit: string;
  integer?: boolean;
  /** The value shown, when it is not the parameter's own number (a point's axis). */
  shown?: number;
  send?: GestureSender<number>;
  disabled: boolean;
  testId: string;
}) {
  const { values, time, frame } = use(AnimationContext);
  const evaluated = instanceValues(values.get(item.clip.id), instance);
  const own =
    param.id === MIX_PARAM ? displayMix(instance, evaluated) : shownParam(instance, param, evaluated);
  const value = shown ?? (typeof own === "number" ? own : 0);
  const pick = (clip: LookClip) => clip.effects.find((entry) => entry.id === instance.id) ?? null;
  const toggle = effectKeyframeToggle([item.clip], pick, param.id, time, frame);
  const action = toggle.state === "on" ? t.keyframes.remove(label) : t.keyframes.add(label);
  const sender = send ?? ((n: number, phase) => effectParamSender(reference, param.id)(n, phase));
  return (
    <SliderField
      label={label}
      value={value}
      disabled={disabled || toggle.outside}
      min={scale.min}
      max={scale.max}
      step={scale.step}
      toSlider={(model) => model * scale.factor}
      fromSlider={(position) => position / scale.factor}
      format={(model) => (integer ? String(Math.round(model)) : formatScaled(model, scale))}
      parse={(text) => {
        const parsed = parseScaled(text, scale);
        return parsed === null || !integer ? parsed : Math.round(parsed);
      }}
      unit={unit}
      actions={
        param.animatable ? (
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
        ) : undefined
      }
      send={sender}
      testId={testId}
    />
  );
}
