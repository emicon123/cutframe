/**
 * Inspector → Cutout (F4.01, F4.02, task 0930; design `local-cutout.md` §2, §7): "Remove background"
 * for the selected clips with its edge settings, and for one clip what is kept (people, or a tracked
 * object with the Keep and Remove brushes). Below, whether the cutout is prepared, the progress of
 * the job and the button that starts it. The subject and the state also show without "Remove
 * background" while another effect (person outline…) uses the cutout.
 */
import { Brush, Eraser } from "lucide-react";
import { useEffect, useId, useRef } from "react";
import { useStore } from "zustand";
import { useShallow } from "zustand/react/shallow";

import type { CutoutState, TrackedRegionView } from "@/bindings";
import { Button } from "@/components/ui/button";
import { NativeSelect } from "@/components/ui/native-select";
import { setPackageParam } from "@/features/compositing/compositingActions";
import {
  cancelCutout,
  clearCutoutMarks,
  prepareCutouts,
  setBackgroundRemoval,
  setCutoutSubject,
} from "@/features/cutout/cutoutActions";
import {
  armBrush,
  CUTOUT_ID,
  cutoutObjects,
  disarmBrush,
  removalOf,
  subjectOf,
  useCutoutStore,
} from "@/features/cutout/cutoutStore";
import { InlineJobProgress } from "@/features/jobs/InlineJobProgress";
import type { SliderScale } from "@/features/looks/looks";
import {
  armTracking,
  canTrackObjects,
  cancelTracking,
  disarmTracking,
  playheadInside,
  trackDisabledReason,
  useTrackingStore,
} from "@/features/tracking/objectTracking";
import { regionLabel } from "@/features/tracking/regionName";
import { jobStageText, t } from "@/i18n";
import { playheadStore } from "@/stores/playheadStore";
import { useUiStore } from "@/stores/uiStore";

import { CheckField } from "./fields";
import { PackageSlider } from "./packageFields";
import { anyLocked, type InspectorItem, type SectionProps, shared } from "./sections";

const tc = t.inspector.cutout;
const tt = t.inspector.tracking;

/** The manifest ranges (`effects/cutout`); feather, at most 0.05, shows as a part of that. */
const SLIDERS: { id: "shift" | "feather"; label: string; scale: SliderScale }[] = [
  { id: "shift", label: tc.edge, scale: { min: -100, max: 100, step: 1, factor: 100 } },
  { id: "feather", label: tc.feather, scale: { min: 0, max: 100, step: 2, factor: 2000 } },
];

export function CutoutSection({ targets, project }: SectionProps) {
  const ids = targets.map((item) => item.clip.id);
  const locked = anyLocked(targets);
  const on = shared(targets, (item) => removalOf(item.clip)?.enabled ?? false, false);
  const inverted = shared(targets, (item) => removalOf(item.clip)?.params.invert?.value === true, false);
  const states = useCutoutStore(useShallow((s) => ids.map((id) => s.states.get(id) ?? null)));
  const allOn = on.value && !on.mixed;
  const [single] = targets;
  const used = allOn || states.some((state) => state !== null);
  const requested = useUiStore((s) => s.cutoutRequested);
  const root = useRef<HTMLDivElement>(null);

  // "Remove background…" in the AI menu brings the section into view.
  useEffect(() => {
    if (!requested) return;
    root.current?.scrollIntoView({ block: "center" });
    useUiStore.getState().setCutoutRequested(false);
  }, [requested]);

  return (
    <div ref={root} className="flex flex-col gap-3">
      <CheckField
        label={tc.removeBackground}
        checked={on.value}
        mixed={on.mixed}
        disabled={locked}
        testId="cutout-enable"
        onChange={(next) => void setBackgroundRemoval(ids, next)}
      />
      {!used && !on.mixed && <Hint>{tc.hint}</Hint>}
      {used &&
        (targets.length === 1 && single ? (
          <Subject item={single} regions={project.trackedRegions} disabled={locked} />
        ) : (
          <Hint>{tc.oneClip}</Hint>
        ))}
      {allOn && (
        <>
          {SLIDERS.map(({ id, label, scale }) => (
            <PackageSlider
              key={id}
              targets={targets}
              effect={CUTOUT_ID}
              param={{ id, default: 0 }}
              label={label}
              scale={scale}
              unit={t.inspector.units.percent}
              disabled={locked}
              testId={`cutout-${id}`}
            />
          ))}
          <CheckField
            label={tc.invert}
            checked={inverted.value}
            mixed={inverted.mixed}
            disabled={locked}
            testId="cutout-invert"
            onChange={(next) => setPackageParam(ids, CUTOUT_ID, "invert", next)}
          />
        </>
      )}
      <Preparation targets={targets} states={states} />
      {used && targets.length === 1 && single && subjectOf(single.clip).kind === "object" && (
        <Brushes item={single} disabled={locked} />
      )}
    </div>
  );
}

const Hint = ({ children, testId, state }: { children: string; testId?: string; state?: string }) => (
  <p className="text-2xs text-muted-foreground" data-testid={testId} data-state={state}>
    {children}
  </p>
);

/** People, or one of the clip's tracked objects; a new one can be tracked from here. */
function Subject({
  item,
  regions,
  disabled,
}: {
  item: InspectorItem;
  regions: readonly TrackedRegionView[];
  disabled: boolean;
}) {
  const id = useId();
  if (item.media?.kind !== "video") return <Hint testId="cutout-photo-hint">{tc.photo}</Hint>;
  const subject = subjectOf(item.clip);
  const objects = cutoutObjects(item, regions);
  return (
    <>
      <div className="grid grid-cols-[5rem_1fr] items-center gap-2 text-xs">
        <label htmlFor={id} className="text-muted-foreground">
          {tc.subject}
        </label>
        <NativeSelect
          id={id}
          className="h-7 min-w-0 px-2 text-xs"
          value={subject.kind === "object" ? subject.region : "people"}
          disabled={disabled}
          data-testid="cutout-subject"
          onChange={({ target: { value } }) =>
            void setCutoutSubject(
              item.clip.id,
              value === "people" ? { kind: "people" } : { kind: "object", region: value },
            )
          }
        >
          <option value="people">{tc.people}</option>
          <optgroup label={tc.object}>
            {objects.map((region) => (
              <option key={region.id} value={region.id}>
                {regionLabel(region)}
              </option>
            ))}
            {objects.length === 0 && <option disabled>{tc.noObjects}</option>}
          </optgroup>
        </NativeSelect>
      </div>
      {canTrackObjects(item) && <TrackObject item={item} />}
    </>
  );
}

/** "Track object" of the Effects section, within reach of the subject. */
function TrackObject({ item }: { item: InspectorItem }) {
  const { drawing, job } = useTrackingStore(useShallow((s) => ({ drawing: s.drawing, job: s.job })));
  const inside = useStore(playheadStore, (s) => playheadInside(item.clip, s.time));
  if (job?.clip === item.clip.id)
    return (
      <InlineJobProgress
        label={tt.progress}
        progress={job.progress}
        cancelling={job.cancelling}
        onCancel={cancelTracking}
        testId="cutout-track-progress"
      />
    );
  const armed = drawing?.clip === item.clip.id;
  const reason = trackDisabledReason(item, job, inside);
  return (
    <>
      {/* A disabled button gets no pointer events, so the reason sits on a wrapper. */}
      <span title={reason ?? tt.buttonHint} className="flex">
        <Button
          size="xs"
          variant={armed ? "secondary" : "outline"}
          className="flex-1"
          aria-pressed={armed}
          disabled={!armed && reason !== null}
          data-testid="cutout-track"
          onClick={() => (armed ? disarmTracking() : armTracking(item.clip.id))}
        >
          {tt.button}
        </Button>
      </span>
      {armed && <Hint>{tt.drawHint}</Hint>}
    </>
  );
}

/** What is prepared, the running job, or the button that prepares the rest. */
function Preparation({
  targets,
  states,
}: {
  targets: readonly InspectorItem[];
  states: readonly (CutoutState | null)[];
}) {
  const job = useCutoutStore((s) => s.job);
  const missing = targets.filter((_, i) => states[i]?.kind === "missing");
  const has = (test: (state: CutoutState) => boolean) => states.some((s) => s !== null && test(s));

  if (has((s) => s.kind === "preparing")) {
    if (!job)
      return (
        <Hint testId="cutout-state" state="preparing">
          {tc.running}
        </Hint>
      );
    return (
      <>
        <InlineJobProgress
          label={job.stage === "downloadingModel" ? jobStageText(job.stage) : tc.running}
          progress={job.progress}
          cancelling={job.cancelling}
          onCancel={cancelCutout}
          testId="cutout-progress"
        />
        <Hint>{tc.keepWorking}</Hint>
      </>
    );
  }
  if (missing.length > 0) {
    const outdated = has((s) => s.kind === "missing" && s.outdated);
    const kinds = new Set(
      missing.flatMap((item) => (item.media?.kind === "video" ? [subjectOf(item.clip).kind] : [])),
    );
    return (
      <>
        <Hint testId="cutout-state" state="missing">
          {outdated ? tc.outdated : tc.missing}
        </Hint>
        <Button
          size="xs"
          variant="outline"
          disabled={job !== null}
          data-testid="cutout-prepare"
          onClick={() => void prepareCutouts(missing.map((item) => item.clip.id))}
        >
          {outdated ? tc.update : tc.prepare}
        </Button>
        {job !== null && <Hint>{tc.busy}</Hint>}
        {[...kinds].map((kind) => (
          <Hint key={kind}>{tc.takes[kind]}</Hint>
        ))}
      </>
    );
  }
  if (has((s) => s.kind === "unavailable"))
    return (
      <Hint testId="cutout-state" state="unavailable">
        {tc.offline}
      </Hint>
    );
  if (has((s) => s.kind === "ready" && s.gaps))
    return (
      <Hint testId="cutout-state" state="gaps">
        {tc.gaps}
      </Hint>
    );
  if (has((s) => s.kind === "ready"))
    return (
      <Hint testId="cutout-state" state="ready">
        {tc.ready}
      </Hint>
    );
  return null;
}

/** Keep and Remove paint on the preview; a click on the pressed one puts the brush away. */
function Brushes({ item, disabled }: { item: InspectorItem; disabled: boolean }) {
  const { clip, media } = item;
  const brush = useCutoutStore((s) => (s.brush?.clip === clip.id ? s.brush : null));
  const inside = useStore(playheadStore, (s) => playheadInside(clip, s.time));
  const subject = subjectOf(clip);
  const marks = subject.kind === "object" ? (subject.marks?.length ?? 0) : 0;
  const reason = disabled
    ? t.errors.kinds.trackLocked
    : media?.status !== "online"
      ? tc.offline
      : inside
        ? null
        : tt.outside;
  return (
    <>
      <div className="flex flex-wrap items-center gap-1.5">
        {([true, false] as const).map((keep) => {
          const armed = brush?.keep === keep;
          const Icon = keep ? Brush : Eraser;
          return (
            <span key={String(keep)} title={reason ?? tc.brushHint}>
              <Button
                size="xs"
                variant={armed ? "secondary" : "outline"}
                aria-pressed={armed}
                disabled={!armed && reason !== null}
                data-testid={keep ? "cutout-keep" : "cutout-remove"}
                onClick={() => (armed ? disarmBrush() : armBrush(clip.id, keep))}
              >
                <Icon aria-hidden />
                {keep ? tc.keep : tc.remove}
              </Button>
            </span>
          );
        })}
        <Button
          size="xs"
          variant="ghost"
          disabled={disabled || marks === 0}
          data-testid="cutout-clear-marks"
          onClick={() => clearCutoutMarks(clip.id)}
        >
          {tc.clearMarks}
        </Button>
      </div>
      {brush && <Hint testId="cutout-brush-hint">{tc.brushHint}</Hint>}
    </>
  );
}
