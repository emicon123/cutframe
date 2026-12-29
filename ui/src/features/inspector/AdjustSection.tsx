/**
 * Inspector → Adjust (F2.29-F2.36; design `effects.md` task 0540 §A, §J): the `adjust`
 * package's sliders in collapsible groups (Light, Colour, Tone, HSL, Curves, Detail, LUT), each a gesture with
 * a keyframe diamond; Auto, Reset, Apply to all and Save preset; the user's presets; the LUT
 * picker. Sliders show neutral values on clips without `adjust`: the first change adds it.
 */
import { ChevronDown, CircleAlert, Trash2 } from "lucide-react";
import { type ReactNode, useEffect, useId, useState } from "react";

import type { EffectInfo_Serialize, LutView, ParamInfo_Serialize } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { NativeSelect } from "@/components/ui/native-select";
import { localized } from "@/features/library/effects";
import {
  applyLookToAll,
  autoAdjust,
  ensureAdjust,
  importLutFile,
  locateLut,
  lookParamSender,
  resetLook,
  setLut,
} from "@/features/looks/lookActions";
import {
  ADJUST_ID,
  type AdjustGroup,
  type AdjustGroupId,
  adjustGroups,
  canAutoAdjust,
  HSL_COLOURS,
  type HslColour,
  hslParams,
  isParamAnimated,
  type KindMap,
  lookOf,
  presetName,
  sharedLut,
  sliderScale,
} from "@/features/looks/looks";
import {
  applyPreset,
  deletePreset,
  loadPresets,
  savePreset,
  usePresetStore,
} from "@/features/looks/presetStore";
import { locale, t } from "@/i18n";
import { cn } from "@/lib/utils";

import { CurvesGroup } from "./CurvesGroup";
import { LookEnabledButton, LookSlider, useLookCatalog } from "./lookFields";
import { anyLocked, type InspectorItem, type SectionProps } from "./sections";

const ta = t.inspector.adjust;

export function AdjustSection({ targets, project }: SectionProps) {
  const { effects, kinds } = useLookCatalog();
  const ids = targets.map((item) => item.clip.id);
  const disabled = anyLocked(targets);
  const instances = targets.flatMap((item) => lookOf(item.clip, "adjust", kinds) ?? []);
  const adjust = effects?.find((effect) => effect.id === ADJUST_ID) ?? null;
  const [only] = targets;
  const single = targets.length === 1 && only !== undefined && instances.length === 1 ? only : null;
  const auto = targets.every((item) => canAutoAdjust(item.clip));
  // It looks at several frames of each clip: seconds for 4K footage.
  const [measuring, setMeasuring] = useState(false);
  const enhance = async () => {
    setMeasuring(true);
    await autoAdjust(ids);
    setMeasuring(false);
  };

  if (effects === null) return <p className="text-xs text-muted-foreground">{t.inspector.filter.loading}</p>;

  return (
    <>
      <div className="flex flex-wrap items-center gap-1">
        <Button
          variant="outline"
          size="xs"
          title={auto ? ta.autoHint : ta.autoUnavailable}
          disabled={disabled || !auto || measuring}
          aria-busy={measuring}
          data-testid="inspector-adjust-auto"
          onClick={() => void enhance()}
        >
          {measuring ? ta.autoRunning : ta.auto}
        </Button>
        <Button
          variant="outline"
          size="xs"
          title={ta.resetHint}
          disabled={disabled || instances.length === 0}
          data-testid="inspector-adjust-reset"
          onClick={() => resetLook(ids, "adjust")}
        >
          {ta.reset}
        </Button>
        <Button
          variant="outline"
          size="xs"
          title={ta.applyToAllHint}
          disabled={disabled || single === null || single.clip.visual == null}
          data-testid="inspector-adjust-apply-all"
          onClick={() => single && applyLookToAll(single.clip.id, "adjust")}
        >
          {ta.applyToAll}
        </Button>
        <span className="ml-auto">
          <LookEnabledButton instances={instances} ids={ids} kind="adjust" disabled={disabled} />
        </span>
      </div>

      {adjust &&
        adjustGroups(adjust.params).map((group) => (
          <Group key={group.id} id={group.id}>
            {group.id === "lut" && (
              <LutPicker targets={targets} kinds={kinds} luts={project.luts} disabled={disabled} />
            )}
            {group.id === "curves" ? (
              <CurvesGroup params={group.params} targets={targets} kinds={kinds} disabled={disabled} />
            ) : group.id === "hsl" ? (
              <HslSliders group={group} targets={targets} kinds={kinds} disabled={disabled} />
            ) : (
              <Sliders group={group} targets={targets} kinds={kinds} disabled={disabled} />
            )}
          </Group>
        ))}

      <Presets targets={targets} kinds={kinds} adjust={adjust} single={single} disabled={disabled} />
    </>
  );
}

/** The groups that start closed: tall, and not needed for a quick correction. */
const CLOSED_AT_FIRST: readonly AdjustGroupId[] = ["hsl", "curves"];

/** A collapsible group of sliders. */
function Group({ id, children }: { id: AdjustGroupId; children: ReactNode }) {
  const [open, setOpen] = useState(!CLOSED_AT_FIRST.includes(id));
  const panel = useId();
  return (
    <div className="flex flex-col gap-2">
      <button
        type="button"
        aria-expanded={open}
        aria-controls={panel}
        data-testid={`inspector-adjust-group-${id}`}
        className="flex items-center gap-1 rounded-sm text-left text-xs font-semibold text-muted-foreground hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
        onClick={() => setOpen((value) => !value)}
      >
        <ChevronDown className={cn("size-3.5 transition-transform", !open && "-rotate-90")} aria-hidden />
        {ta.groups[id]}
      </button>
      {open && (
        <div id={panel} className="flex flex-col gap-3 pl-1">
          {children}
        </div>
      )}
    </div>
  );
}

function Sliders({
  group,
  targets,
  kinds,
  disabled,
}: {
  group: AdjustGroup;
  targets: readonly InspectorItem[];
  kinds: KindMap;
  disabled: boolean;
}) {
  const ids = targets.map((item) => item.clip.id);
  return group.params.map((param: ParamInfo_Serialize) => (
    // A drag on clips without `adjust` adds a neutral one first, so its updates have a target.
    <div key={param.id} onPointerDownCapture={() => !disabled && ensureAdjust(ids)}>
      <LookSlider
        targets={targets}
        kind="adjust"
        kinds={kinds}
        param={param}
        label={localized(param.name, locale)}
        scale={sliderScale(param)}
        disabled={disabled}
        send={lookParamSender(ids, "adjust", param.id)}
        testId={`inspector-adjust-${param.id}`}
      />
    </div>
  ));
}

const SWATCHES: Readonly<Record<HslColour, string>> = {
  Red: "bg-[#e5342c]",
  Orange: "bg-[#f08a24]",
  Yellow: "bg-[#ecd02b]",
  Green: "bg-[#3fae49]",
  Aqua: "bg-[#2bb8b8]",
  Blue: "bg-[#3563e0]",
  Purple: "bg-[#8440d6]",
  Magenta: "bg-[#d63fc0]",
};

/** F3.25: pick a colour, then change its hue, saturation and lightness. */
function HslSliders({ group, ...rest }: Parameters<typeof Sliders>[0]) {
  const [colour, setColour] = useState<HslColour>("Red");
  const wanted = hslParams(colour);
  /** Some clip has a value or keyframes on a slider of `of`. */
  const isSet = (of: HslColour) =>
    rest.targets.some((item) => {
      const instance = lookOf(item.clip, "adjust", rest.kinds);
      return (
        instance !== null &&
        hslParams(of).some((id) => isParamAnimated(instance, id) || (instance.params[id]?.value ?? 0) !== 0)
      );
    });
  return (
    <>
      <div role="group" aria-label={ta.hsl.choose} className="flex justify-between gap-1">
        {HSL_COLOURS.map((name) => {
          const label = isSet(name) ? ta.hsl.changed(ta.hsl.colours[name]) : ta.hsl.colours[name];
          return (
            <button
              key={name}
              type="button"
              aria-label={label}
              title={label}
              aria-pressed={name === colour}
              data-testid={`inspector-adjust-hsl-${name}`}
              className="flex flex-col items-center gap-1 rounded-sm p-0.5 focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
              onClick={() => setColour(name)}
            >
              <span
                className={cn(
                  "size-5 rounded-full border-2",
                  SWATCHES[name],
                  name === colour ? "border-foreground" : "border-transparent",
                )}
              />
              <span className={cn("size-1 rounded-full", isSet(name) && "bg-primary")} />
            </button>
          );
        })}
      </div>
      <Sliders
        key={colour}
        group={{ ...group, params: group.params.filter((param) => wanted.includes(param.id)) }}
        {...rest}
      />
    </>
  );
}

/** The LUT of the clips' `adjust`: a project LUT, "Import .cube…", and "Locate…" when missing. */
function LutPicker({
  targets,
  kinds,
  luts,
  disabled,
}: {
  targets: readonly InspectorItem[];
  kinds: KindMap;
  luts: readonly LutView[];
  disabled: boolean;
}) {
  const id = useId();
  const ids = targets.map((item) => item.clip.id);
  const lut = sharedLut(
    targets.map((item) => item.clip),
    kinds,
  );
  const current = lut.mixed ? null : (luts.find((item) => item.id === lut.value) ?? null);
  return (
    <div className="flex flex-col gap-1.5">
      <label htmlFor={id} className="text-xs text-muted-foreground">
        {ta.lut}
      </label>
      <div className="flex items-center gap-2">
        <NativeSelect
          id={id}
          className="h-7 min-w-0 flex-1 text-xs"
          value={lut.mixed ? "" : (lut.value ?? "")}
          disabled={disabled}
          data-testid="inspector-adjust-lut"
          onChange={(event) => setLut(ids, event.target.value === "" ? null : event.target.value)}
        >
          <option value="">{lut.mixed ? t.inspector.mixed : ta.lutNone}</option>
          {luts.map((item) => (
            <option key={item.id} value={item.id}>
              {item.missing ? `${item.name} (${ta.lutMissing})` : item.name}
            </option>
          ))}
        </NativeSelect>
        <Button
          variant="outline"
          size="xs"
          disabled={disabled}
          data-testid="inspector-adjust-import-lut"
          onClick={() => void importLutFile(ids)}
        >
          {ta.importLut}
        </Button>
      </div>
      {current?.missing && (
        <div className="flex items-center gap-1.5 text-xs" data-testid="inspector-adjust-lut-missing">
          <CircleAlert className="size-3.5 shrink-0 text-destructive" aria-hidden />
          <span className="flex-1" title={current.path}>
            {ta.lutMissingHint(current.name)}
          </span>
          <Button
            variant="outline"
            size="xs"
            data-testid="inspector-adjust-locate-lut"
            onClick={() => void locateLut(current.id)}
          >
            {ta.locateLut}
          </Button>
        </div>
      )}
    </div>
  );
}

/** "Save preset" (inline name field) and the saved presets: apply and delete. */
function Presets({
  targets,
  kinds,
  adjust,
  single,
  disabled,
}: {
  targets: readonly InspectorItem[];
  kinds: KindMap;
  adjust: EffectInfo_Serialize | null;
  single: InspectorItem | null;
  disabled: boolean;
}) {
  const presets = usePresetStore((s) => s.presets);
  const [naming, setNaming] = useState<string | null>(null);
  useEffect(() => {
    void loadPresets();
  }, []);
  const ids = targets.map((item) => item.clip.id);
  const name = naming === null ? null : presetName(naming);
  const source = single ? lookOf(single.clip, "adjust", kinds) : null;

  const save = async () => {
    if (!single || !source || name === null) return;
    if (await savePreset({ clip: single.clip.id, effect: source.id }, name)) setNaming(null);
  };

  return (
    <div className="flex flex-col gap-1.5" data-testid="inspector-adjust-presets">
      <div className="flex items-center justify-between gap-2">
        <span className="text-xs font-semibold text-muted-foreground">{ta.presets}</span>
        {naming === null && (
          <Button
            variant="outline"
            size="xs"
            disabled={source === null}
            data-testid="inspector-adjust-save-preset"
            onClick={() => setNaming("")}
          >
            {ta.savePreset}
          </Button>
        )}
      </div>
      {naming !== null && (
        <form
          className="flex items-center gap-1"
          onSubmit={(event) => {
            event.preventDefault();
            void save();
          }}
        >
          <Input
            autoFocus
            aria-label={ta.presetName}
            placeholder={ta.presetName}
            title={ta.presetNameHint}
            maxLength={64}
            value={naming}
            className="h-7 text-xs"
            data-testid="inspector-adjust-preset-name"
            onChange={(event) => setNaming(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Escape") {
                event.stopPropagation();
                setNaming(null);
              }
            }}
          />
          <Button type="submit" size="xs" disabled={name === null} data-testid="inspector-adjust-preset-save">
            {ta.save}
          </Button>
          <Button type="button" variant="ghost" size="xs" onClick={() => setNaming(null)}>
            {ta.cancel}
          </Button>
        </form>
      )}
      {presets !== null && presets.length === 0 && (
        <p className="text-xs text-muted-foreground">{ta.noPresets}</p>
      )}
      {presets !== null && presets.length > 0 && (
        <ul className="flex flex-col gap-0.5">
          {presets.map((preset) => (
            <li key={preset.id} className="flex items-center gap-1">
              <Button
                variant="ghost"
                size="xs"
                className="min-w-0 flex-1 justify-start truncate"
                title={ta.applyPreset(preset.name)}
                aria-label={ta.applyPreset(preset.name)}
                disabled={disabled || adjust === null}
                data-testid="inspector-adjust-preset"
                onClick={() => applyPreset(ids, preset.id)}
              >
                {preset.name}
              </Button>
              <Button
                variant="ghost"
                size="icon-xs"
                title={ta.deletePreset(preset.name)}
                aria-label={ta.deletePreset(preset.name)}
                onClick={() => void deletePreset(preset.id)}
              >
                <Trash2 aria-hidden />
              </Button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
