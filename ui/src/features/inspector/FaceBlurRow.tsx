/**
 * Inspector → Effects → Blur faces (F3.39, task 0765; design `face-tracking.md` §2, §6): Blur /
 * Mosaic, strength and the button that finds the clip's faces in the background and adds a
 * tracked `privacy-blur` per face; "Find faces" only lists them, to blur the chosen ones
 * (task 0775, `FaceList`). While the analysis of this clip runs, a progress bar and Cancel.
 */
import { useShallow } from "zustand/react/shallow";

import type { FaceBlurMode, TrackedRegionView } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Slider } from "@/components/ui/slider";
import {
  canBlurFaces,
  cancelFaceBlur,
  disabledReason,
  type FaceBlurJob,
  setFaceBlurMode,
  setFaceBlurStrength,
  startFaceBlur,
  startFindFaces,
  strengthRange,
  useFaceBlurStore,
} from "@/features/effects/faceBlur";
import { t } from "@/i18n";
import { cn } from "@/lib/utils";

import { FaceList } from "./FaceList";
import { useLookCatalog } from "./lookFields";
import type { InspectorItem } from "./sections";

const tf = t.inspector.faceBlur;

const MODES: readonly FaceBlurMode[] = ["blur", "mosaic"];

export function FaceBlurRow({
  item,
  regions,
}: {
  item: InspectorItem;
  regions: readonly TrackedRegionView[];
}) {
  const { job, mode, strength } = useFaceBlurStore(
    useShallow((s) => ({ job: s.job, mode: s.mode, strength: s.strength })),
  );
  const { effects } = useLookCatalog();
  if (!canBlurFaces(item)) return null;
  const range = strengthRange(effects);
  const value = Math.min(range.max, Math.max(range.min, strength ?? range.default));
  const running = job?.clip === item.clip.id ? job : null;
  const reason = disabledReason(item, job);
  return (
    <div className="flex flex-col gap-2 rounded-md border p-2" data-testid="face-blur-row">
      <span className="text-xs font-medium">{tf.title}</span>
      {running ? (
        <FaceBlurProgress job={running} />
      ) : (
        <>
          <div role="group" aria-label={tf.mode} className="flex gap-1" data-testid="face-blur-mode">
            {MODES.map((option) => (
              <Button
                key={option}
                size="xs"
                variant={mode === option ? "secondary" : "outline"}
                className="flex-1"
                aria-pressed={mode === option}
                data-testid={`face-blur-mode-${option}`}
                onClick={() => setFaceBlurMode(option)}
              >
                {tf.modes[option]}
              </Button>
            ))}
          </div>
          <div className="flex flex-col gap-1.5">
            <div className="flex items-baseline justify-between gap-2">
              <span className="text-xs text-muted-foreground">{tf.strength}</span>
              <span className="text-xs text-muted-foreground tabular-nums">
                {String(Number(value.toFixed(3)))}
              </span>
            </div>
            <Slider
              aria-label={tf.strength}
              data-testid="face-blur-strength"
              min={range.min}
              max={range.max}
              step={range.step}
              value={[value]}
              onValueChange={([next]) => {
                if (next !== undefined) setFaceBlurStrength(next);
              }}
            />
          </div>
          {/* A disabled button gets no pointer events, so the reason sits on a wrapper. */}
          <span title={reason ?? tf.hint} className="flex gap-1">
            <Button
              size="xs"
              variant="outline"
              className="flex-1"
              disabled={reason !== null}
              data-testid="face-blur-button"
              onClick={() => void startFaceBlur(item.clip.id, range.default)}
            >
              {tf.button}
            </Button>
            <Button
              size="xs"
              variant="outline"
              className="flex-1"
              disabled={reason !== null}
              data-testid="find-faces-button"
              onClick={() => void startFindFaces(item.clip.id)}
            >
              {tf.find}
            </Button>
          </span>
          <p className="text-2xs text-muted-foreground" data-testid="face-blur-hint">
            {reason ?? tf.hint}
          </p>
        </>
      )}
      <FaceList item={item} regions={regions} defaultStrength={range.default} />
    </div>
  );
}

function FaceBlurProgress({ job }: { job: FaceBlurJob }) {
  const percent = job.progress === null ? null : Math.round(Math.min(1, Math.max(0, job.progress)) * 100);
  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex items-baseline justify-between gap-2 text-xs">
        <span>{tf.progress}</span>
        <span className="text-muted-foreground tabular-nums">
          {percent === null ? "" : tf.percent(percent)}
        </span>
      </div>
      <div
        role="progressbar"
        aria-label={tf.progressLabel}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={percent ?? undefined}
        className="h-1.5 overflow-hidden rounded-full bg-muted"
        data-testid="face-blur-progress"
      >
        <div
          className={cn("h-full bg-primary transition-[width]", percent === null && "w-1/3 animate-pulse")}
          style={percent === null ? undefined : { width: `${percent}%` }}
        />
      </div>
      <div>
        <Button
          size="xs"
          variant="outline"
          disabled={job.cancelling}
          data-testid="face-blur-cancel"
          onClick={cancelFaceBlur}
        >
          {job.cancelling ? tf.cancelling : tf.cancel}
        </Button>
      </div>
    </div>
  );
}
