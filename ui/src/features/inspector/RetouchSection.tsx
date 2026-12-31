/**
 * Inspector → Retouch (F4.07, F4.08, task 1040; design `face-retouch.md` §6): a switch with sliders
 * for each effect on the faces (skin, teeth, eyes, makeup, face shape) and for the shape of the body.
 * Below the faces, whether they were found, the progress of the job and the button that starts it.
 * The box around the body is dragged on the preview like a mask, or follows a tracked object.
 */
import { type ReactNode, useEffect, useRef } from "react";
import { useShallow } from "zustand/react/shallow";

import type { CutoutState, Rgba8 } from "@/bindings";
import { Button } from "@/components/ui/button";
import { packageParamSender, resetPackage } from "@/features/compositing/compositingActions";
import { instanceOf } from "@/features/compositing/mask";
import { InlineJobProgress } from "@/features/jobs/InlineJobProgress";
import type { SliderScale } from "@/features/looks/looks";
import {
  applyMakeup,
  applyRetouchToAll,
  cancelFaces,
  findFaces,
  setRetouch,
} from "@/features/retouch/retouchActions";
import {
  BODY_ID,
  FACE_EFFECTS,
  type FaceEffect,
  MAKEUP_ID,
  MAKEUP_PRESET_IDS,
  MAKEUP_PRESETS,
  makeupPresetOf,
  type RetouchEffect,
  useFaceStore,
} from "@/features/retouch/retouchStore";
import { t } from "@/i18n";
import { useUiStore } from "@/stores/uiStore";

import { FollowObjectSelect } from "./EffectsSection";
import { CheckField, ColorField, FieldGroup } from "./fields";
import { PackageSlider } from "./packageFields";
import { anyLocked, type InspectorItem, type SectionProps, shared } from "./sections";

const tr = t.inspector.retouch;

const AMOUNT: SliderScale = { min: 0, max: 100, step: 1, factor: 100 };
/** Both ways from the middle, which changes nothing. */
const SHAPE: SliderScale = { min: -100, max: 100, step: 1, factor: 100 };
/** In percent of the picture height, like a mask. */
const SIZE: SliderScale = { min: 1, max: 400, step: 1, factor: 100 };
const TURN: SliderScale = { min: -360, max: 360, step: 1, factor: 1 };

type Slider = { id: string; label: string; default: number; scale: SliderScale; degrees?: boolean };

/** The sliders with the manifest defaults and ranges (`effects/<id>/effect.json`). */
const SLIDERS: Record<RetouchEffect, readonly Slider[]> = {
  "skin-smooth": [
    { id: "amount", label: tr.amount, default: 0.5, scale: AMOUNT },
    { id: "texture", label: tr.texture, default: 0.3, scale: AMOUNT },
  ],
  "teeth-whiten": [{ id: "amount", label: tr.amount, default: 0.5, scale: AMOUNT }],
  "eye-brighten": [{ id: "amount", label: tr.amount, default: 0.5, scale: AMOUNT }],
  makeup: [
    { id: "lips", label: tr.lips, default: 0.45, scale: AMOUNT },
    { id: "blush", label: tr.blush, default: 0.3, scale: AMOUNT },
    { id: "shadow", label: tr.shadow, default: 0.3, scale: AMOUNT },
    { id: "liner", label: tr.liner, default: 0, scale: AMOUNT },
  ],
  "face-reshape": [
    { id: "slim", label: tr.slimFace, default: 0.3, scale: SHAPE },
    { id: "jaw", label: tr.jaw, default: 0.2, scale: SHAPE },
    { id: "chin", label: tr.chin, default: 0, scale: SHAPE },
    { id: "eyes", label: tr.eyeSize, default: 0, scale: SHAPE },
    { id: "nose", label: tr.nose, default: 0, scale: SHAPE },
    { id: "smile", label: tr.smile, default: 0, scale: SHAPE },
  ],
  "body-reshape": [
    { id: "slim", label: tr.slimBody, default: 0.3, scale: SHAPE },
    { id: "waist", label: tr.waist, default: 0, scale: SHAPE },
    { id: "legs", label: tr.legs, default: 0, scale: SHAPE },
    { id: "width", label: tr.boxWidth, default: 0.5, scale: SIZE },
    { id: "height", label: tr.boxHeight, default: 0.9, scale: SIZE },
    { id: "rotation", label: tr.boxRotation, default: 0, scale: TURN, degrees: true },
  ],
};

const MAKEUP_COLOURS = [
  { id: "lipColour", label: tr.lipColour },
  { id: "blushColour", label: tr.blushColour },
  { id: "shadowColour", label: tr.shadowColour },
] as const;

export function RetouchSection({ targets, project }: SectionProps) {
  const ids = targets.map((item) => item.clip.id);
  const states = useFaceStore(useShallow((s) => ids.map((id) => s.states.get(id) ?? null)));
  const [single] = targets;
  const body = targets.length === 1 && single ? instanceOf(single.clip, BODY_ID) : null;
  const requested = useUiStore((s) => s.retouchRequested);
  const root = useRef<HTMLDivElement>(null);

  // "Retouch face and body…" in the AI menu brings the section into view.
  useEffect(() => {
    if (!requested) return;
    root.current?.scrollIntoView({ block: "start" });
    useUiStore.getState().setRetouchRequested(false);
  }, [requested]);

  return (
    <div ref={root} className="flex flex-col gap-3">
      <FieldGroup label={tr.face}>
        {FACE_EFFECTS.map((effect) => (
          <EffectSwitch key={effect} targets={targets} effect={effect}>
            {effect === MAKEUP_ID && <Makeup targets={targets} />}
          </EffectSwitch>
        ))}
        <Faces targets={targets} states={states} />
      </FieldGroup>
      <FieldGroup label={tr.body}>
        <EffectSwitch targets={targets} effect={BODY_ID}>
          <Hint>{tr.bodyHint}</Hint>
          {single && body && (
            <FollowObjectSelect
              item={single}
              reference={{ clip: single.clip.id, effect: body.id }}
              regions={project.trackedRegions}
              disabled={single.track.locked}
            />
          )}
        </EffectSwitch>
      </FieldGroup>
    </div>
  );
}

const Hint = ({ children, state }: { children: string; state?: string }) => (
  <p className="text-2xs text-muted-foreground" data-testid={state && "retouch-state"} data-state={state}>
    {children}
  </p>
);

/** One effect: its switch and, while it is on, `children`, its sliders and its buttons. */
function EffectSwitch({
  targets,
  effect,
  children,
}: {
  targets: readonly InspectorItem[];
  effect: RetouchEffect;
  children?: ReactNode;
}) {
  const ids = targets.map((item) => item.clip.id);
  const disabled = anyLocked(targets);
  const on = shared(targets, (item) => instanceOf(item.clip, effect)?.enabled ?? false, false);
  const [single] = targets;
  const label = tr.effects[effect];
  return (
    <>
      <CheckField
        label={label}
        checked={on.value}
        mixed={on.mixed}
        disabled={disabled}
        testId={`retouch-${effect}`}
        onChange={(next) => void setRetouch(ids, effect, next)}
      />
      {on.value && !on.mixed && (
        <div role="group" aria-label={label} className="flex flex-col gap-2 border-l pl-2">
          {children}
          {SLIDERS[effect].map(({ degrees, ...slider }) => (
            <PackageSlider
              key={slider.id}
              targets={targets}
              effect={effect}
              param={slider}
              label={slider.label}
              scale={slider.scale}
              unit={degrees ? t.inspector.units.degrees : t.inspector.units.percent}
              disabled={disabled}
              testId={`retouch-${effect}-${slider.id}`}
            />
          ))}
          <div className="flex flex-wrap gap-1">
            <Button
              variant="outline"
              size="xs"
              aria-label={tr.resetLabel(label)}
              disabled={disabled}
              data-testid={`retouch-${effect}-reset`}
              onClick={() => resetPackage(ids, effect)}
            >
              {tr.reset}
            </Button>
            {effect !== BODY_ID && targets.length === 1 && single && (
              <Button
                variant="outline"
                size="xs"
                aria-label={tr.applyToAllLabel(label)}
                title={tr.applyToAllHint}
                disabled={disabled}
                data-testid={`retouch-${effect}-all`}
                onClick={() => void applyRetouchToAll(single.clip.id, effect satisfies FaceEffect)}
              >
                {tr.applyToAll}
              </Button>
            )}
          </div>
        </div>
      )}
    </>
  );
}

/** The presets and the three colours. */
function Makeup({ targets }: { targets: readonly InspectorItem[] }) {
  const ids = targets.map((item) => item.clip.id);
  const disabled = anyLocked(targets);
  const instances = targets.flatMap((item) => instanceOf(item.clip, MAKEUP_ID) ?? []);
  const presets = new Set(instances.map(makeupPresetOf));
  return (
    <>
      <ul className="grid grid-cols-2 gap-1" aria-label={tr.presets}>
        {MAKEUP_PRESET_IDS.map((id) => {
          const selected = presets.size === 1 && presets.has(id);
          return (
            <li key={id}>
              <Button
                variant={selected ? "secondary" : "outline"}
                size="xs"
                className="w-full"
                aria-pressed={selected}
                disabled={disabled}
                data-testid={`retouch-makeup-preset-${id}`}
                onClick={() => void applyMakeup(ids, id)}
              >
                <span
                  aria-hidden
                  className="size-2.5 shrink-0 rounded-full"
                  style={{ backgroundColor: MAKEUP_PRESETS[id].lipColour }}
                />
                {tr.preset[id]}
              </Button>
            </li>
          );
        })}
      </ul>
      {MAKEUP_COLOURS.map(({ id, label }) => {
        const fallback: Rgba8 = MAKEUP_PRESETS.natural[id];
        const colour = shared(
          targets,
          (item) => {
            const value = instanceOf(item.clip, MAKEUP_ID)?.params[id]?.value;
            return typeof value === "string" ? value : fallback;
          },
          fallback,
        );
        const send = packageParamSender(ids, MAKEUP_ID, id);
        return (
          <div key={id} className="flex flex-col gap-1">
            <span className="text-xs text-muted-foreground">{label}</span>
            <ColorField
              label={label}
              hexLabel={tr.hex(label)}
              color={colour.value}
              mixed={colour.mixed}
              disabled={disabled}
              send={(value, phase) => send(value, phase)}
              testId={`retouch-makeup-${id}`}
            />
          </div>
        );
      })}
    </>
  );
}

/** Whether the faces were found, the running job, or the button that looks for the rest. */
function Faces({
  targets,
  states,
}: {
  targets: readonly InspectorItem[];
  states: readonly (CutoutState | null)[];
}) {
  const job = useFaceStore((s) => s.job);
  const has = (kind: CutoutState["kind"]) => states.some((state) => state?.kind === kind);
  if (has("preparing") && job)
    return (
      <>
        <InlineJobProgress
          label={tr.running}
          progress={job.progress}
          cancelling={job.cancelling}
          onCancel={cancelFaces}
          testId="retouch-progress"
        />
        <Hint>{tr.takes}</Hint>
        <Hint>{tr.keepWorking}</Hint>
      </>
    );
  if (has("preparing")) return <Hint state="preparing">{tr.running}</Hint>;
  if (has("missing")) {
    const missing = targets.filter((_, i) => states[i]?.kind === "missing");
    return (
      <>
        <Hint state="missing">{tr.missing}</Hint>
        <Button
          size="xs"
          variant="outline"
          disabled={job !== null}
          data-testid="retouch-find"
          onClick={() => void findFaces(missing.map((item) => item.clip.id))}
        >
          {tr.find}
        </Button>
        <Hint>{job !== null ? tr.busy : tr.takes}</Hint>
      </>
    );
  }
  if (has("unavailable")) return <Hint state="unavailable">{tr.offline}</Hint>;
  return has("ready") ? <Hint state="ready">{tr.ready}</Hint> : <Hint>{tr.hint}</Hint>;
}
