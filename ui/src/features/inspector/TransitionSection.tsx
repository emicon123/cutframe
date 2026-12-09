/**
 * Inspector for a selected cut (task 0550, F2.21, F2.24, F2.25, F2.27; design `effects.md` §2, §7):
 * the transition on it (package, duration, parameters from `ParamInfo`, "Apply to all cuts",
 * "Remove") and a grid of the transition packages that puts one on the cut or replaces it. Values
 * come from the model; drags are ADR-0006 gestures, a typed value or a choice is one commit.
 */
import type {
  EffectInfo_Serialize,
  ParamInfo_Serialize,
  ProjectView_Serialize,
  TransitionView,
} from "@/bindings";
import { Button } from "@/components/ui/button";
import { NativeSelect } from "@/components/ui/native-select";
import { Separator } from "@/components/ui/separator";
import { localized } from "@/features/library/effects";
import { formatScaled, parseScaled, sliderScale } from "@/features/looks/looks";
import { type Cut, locateCut, missingBands, type CutSelection } from "@/features/timeline/transitions";
import { paramValue, paramWidget, transitionGroups } from "@/features/transitions/params";
import {
  applyTransition,
  applyTransitionToAll,
  removeTransition,
  transitionDurationSender,
  transitionParamSender,
} from "@/features/transitions/transitionActions";
import { locale, t } from "@/i18n";
import { beginGesture } from "@/ipc/gesture";
import { frameDuration } from "@/lib/time";

import { CheckField, ColorField, NumberField, SliderField } from "./fields";
import { categoryText, PackageTile } from "./FilterSection";
import { useLookCatalog } from "./lookFields";
import { formatDurationSeconds, parseDuration } from "./values";

const tt = t.inspector.transition;

export function TransitionInspector({
  cut: selection,
  project,
}: {
  cut: CutSelection;
  project: ProjectView_Serialize;
}) {
  const { effects } = useLookCatalog();
  const cut = locateCut(project.tracks, selection.clip);
  if (!cut) return null;
  const locked = project.tracks[cut.track]?.locked ?? false;
  const transition = cut.left.transition;
  const info = transition ? effects?.find((effect) => effect.id === transition.effect.id) : undefined;
  return (
    <div className="flex flex-col overflow-y-auto" data-testid="inspector-transition">
      {locked && <p className="px-3 pt-3 text-xs text-muted-foreground">{t.inspector.locked}</p>}
      <section aria-label={tt.title} className="flex flex-col gap-3 p-3">
        <h3 className="text-xs font-semibold tracking-wide text-muted-foreground uppercase">{tt.title}</h3>
        {transition ? (
          <TransitionFields
            // Remount for another cut, so a half-typed value never jumps to another transition.
            key={cut.left.id}
            cut={cut}
            transition={transition}
            info={info}
            frame={frameDuration(project.settings.frameRate)}
            disabled={locked}
          />
        ) : (
          <p className="text-xs text-muted-foreground">{tt.plainCut}</p>
        )}
      </section>
      <Separator />
      <section aria-label={tt.packages} className="flex flex-col gap-3 p-3">
        <h3 className="text-xs font-semibold tracking-wide text-muted-foreground uppercase">{tt.packages}</h3>
        {effects === null ? (
          <p className="text-xs text-muted-foreground">{tt.loading}</p>
        ) : (
          <PackageGrid
            effects={effects}
            current={transition?.effect.id ?? null}
            disabled={locked}
            onPick={(id) => applyTransition(cut.left.id, id)}
          />
        )}
      </section>
    </div>
  );
}

function TransitionFields({
  cut,
  transition,
  info,
  frame,
  disabled,
}: {
  cut: Cut<ProjectView_Serialize["tracks"][number]["clips"][number]>;
  transition: TransitionView;
  info: EffectInfo_Serialize | undefined;
  frame: number;
  disabled: boolean;
}) {
  const clip = cut.left.id;
  const name = info ? localized(info.name, locale) : transition.effect.id;
  const held = missingBands(cut.time, transition.duration, cut.left.handles, cut.right.handles).length > 0;
  const params =
    transition.missing || !info ? [] : info.params.filter((param) => paramWidget(param) !== null);
  return (
    <>
      <p className="truncate text-sm font-medium" title={name} data-testid="inspector-transition-name">
        {name}
      </p>
      {transition.missing && <p className="text-xs text-muted-foreground">{tt.missing}</p>}
      <div className="flex items-center justify-between gap-2">
        <span className="text-xs text-muted-foreground">{tt.duration}</span>
        <NumberField
          aria-label={tt.duration}
          value={transition.duration}
          disabled={disabled}
          format={formatDurationSeconds}
          parse={(text) => parseDuration(text, frame)}
          unit={t.inspector.units.seconds}
          testId="inspector-transition-duration"
          onCommit={(value) => void beginGesture(transitionDurationSender(clip)).commit(value)}
        />
      </div>
      {held && <p className="text-xs text-muted-foreground">{tt.held}</p>}
      {params.length > 0 && (
        <div role="group" aria-label={tt.settings} className="flex flex-col gap-3">
          {params.map((param) => (
            <ParamControl
              key={param.id}
              clip={clip}
              param={param}
              value={paramValue(transition.params, param)}
              disabled={disabled}
            />
          ))}
        </div>
      )}
      <div className="flex items-center gap-1">
        <Button
          variant="outline"
          size="xs"
          title={tt.removeHint}
          disabled={disabled}
          data-testid="inspector-transition-remove"
          onClick={() => removeTransition(clip)}
        >
          {tt.remove}
        </Button>
        <Button
          variant="outline"
          size="xs"
          className="ml-auto"
          title={tt.applyToAllHint}
          disabled={disabled || transition.missing}
          data-testid="inspector-transition-apply-all"
          onClick={() => void applyTransitionToAll(clip)}
        >
          {tt.applyToAll}
        </Button>
      </div>
    </>
  );
}

/** One parameter with the widget its `ParamInfo` asks for (`paramWidget`). */
function ParamControl({
  clip,
  param,
  value,
  disabled,
}: {
  clip: string;
  param: ParamInfo_Serialize;
  value: ParamInfo_Serialize["default"];
  disabled: boolean;
}) {
  const label = localized(param.name, locale);
  const testId = `inspector-transition-param-${param.id}`;
  const { spec } = param;
  switch (paramWidget(param)) {
    case "slider": {
      const scale = sliderScale(param);
      return (
        <SliderField
          label={label}
          value={typeof value === "number" ? value : 0}
          disabled={disabled}
          min={scale.min}
          max={scale.max}
          step={scale.step}
          toSlider={(model) => model * scale.factor}
          fromSlider={(position) => position / scale.factor}
          format={(model) => formatScaled(model, scale)}
          parse={(text) => parseScaled(text, scale)}
          unit={
            param.unit === "percent"
              ? t.inspector.units.percent
              : param.unit === "degrees"
                ? t.inspector.units.degrees
                : ""
          }
          send={transitionParamSender(clip, param.id)}
          testId={testId}
        />
      );
    }
    case "integer": {
      const min = spec.type === "int" ? spec.min : 0;
      const max = spec.type === "int" ? spec.max : 0;
      return (
        <SliderField
          label={label}
          value={typeof value === "number" ? value : min}
          disabled={disabled}
          min={min}
          max={max}
          format={(model) => String(Math.round(model))}
          parse={(text) => {
            const n = Math.round(Number(text.trim()));
            return text.trim() === "" || !Number.isFinite(n) ? null : Math.min(max, Math.max(min, n));
          }}
          unit=""
          send={transitionParamSender(clip, param.id)}
          testId={testId}
        />
      );
    }
    case "toggle":
      return (
        <CheckField
          label={label}
          checked={value === true}
          disabled={disabled}
          onChange={(checked) => void beginGesture(transitionParamSender(clip, param.id)).commit(checked)}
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
            onChange={(event) =>
              void beginGesture(transitionParamSender(clip, param.id)).commit(event.target.value)
            }
          >
            {(spec.type === "choice" ? spec.options : []).map((option) => (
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
            send={transitionParamSender(clip, param.id)}
            testId={testId}
          />
        </div>
      );
    default:
      return null;
  }
}

/** The transition packages by category; the current one is marked. */
function PackageGrid({
  effects,
  current,
  disabled,
  onPick,
}: {
  effects: readonly EffectInfo_Serialize[];
  current: string | null;
  disabled: boolean;
  onPick: (id: string) => void;
}) {
  return (
    <div className="flex flex-col gap-2" data-testid="inspector-transition-grid">
      {transitionGroups(effects).map((group) => (
        <div key={group.category} className="flex flex-col gap-1">
          <span className="text-2xs font-semibold text-muted-foreground">{categoryText(group.category)}</span>
          <ul className="grid grid-cols-3 gap-1.5">
            {group.effects.map((effect) => {
              const name = localized(effect.name, locale);
              return (
                <li key={effect.id}>
                  <PackageTile
                    name={name}
                    title={tt.apply(name)}
                    effect={effect}
                    selected={current === effect.id}
                    disabled={disabled}
                    testId={`inspector-transition-package-${effect.id}`}
                    onClick={() => onPick(effect.id)}
                  />
                </li>
              );
            })}
          </ul>
        </div>
      ))}
    </div>
  );
}
