/**
 * The loudness popover's content (design `audio-polish.md` §6.2): the live values (momentary,
 * short-term, integrated and true peak since play) and the whole-timeline measurement against
 * YouTube's target, with "Set master to −14 LUFS" when the mix is more than 1 LU off.
 */
import { commands } from "@/bindings";
import { Button } from "@/components/ui/button";
import { t } from "@/i18n";
import { cn } from "@/lib/utils";
import { run } from "@/stores/appStore";
import { useProjectStore } from "@/stores/projectStore";

import { LoudnessTargetSelect } from "./fxFields";
import {
  formatLoudness,
  formatLufs,
  hardLimiting,
  isOverCeiling,
  measureLoudness,
  useLoudnessStore,
  verdict,
  verdictText,
} from "./loudness";
import { SoundJobButton } from "./SoundJobButton";
import { useSoundJobStore } from "./soundJobs";

function Row({
  label,
  value,
  warn = false,
  testId,
}: {
  label: string;
  value: string;
  warn?: boolean;
  testId?: string;
}) {
  return (
    <div className="flex items-baseline justify-between gap-2 text-xs">
      <dt className="text-muted-foreground">{label}</dt>
      <dd className={cn("tabular-nums", warn && "text-destructive")} data-testid={testId}>
        {value}
      </dd>
    </div>
  );
}

/** The popover's content: live values and the whole-timeline measurement. */
export function LoudnessPanel() {
  const live = useLoudnessStore((s) => s.live);
  const l = t.loudness;
  return (
    <div className="grid gap-3">
      <h3 className="text-sm font-semibold">{l.title}</h3>
      <dl className="grid gap-1">
        <Row label={l.momentary} value={formatLufs(live?.momentary)} />
        <Row label={l.shortTerm} value={formatLufs(live?.shortTerm)} />
        <Row label={l.integratedSincePlay} value={formatLufs(live?.integrated)} />
        <Row
          label={l.truePeak}
          value={l.dbtp(formatLoudness(live?.truePeak))}
          warn={isOverCeiling(live?.truePeak ?? null)}
          testId="loudness-live-true-peak"
        />
      </dl>
      <div className="grid gap-2 border-t pt-3">
        <h4 className="text-xs font-semibold">{l.wholeTimeline}</h4>
        <WholeTimeline />
      </div>
      <div className="grid gap-2 border-t pt-3">
        <NormalizeTimeline />
      </div>
    </div>
  );
}

/** Brings the whole timeline to a chosen loudness (F3.13). */
function NormalizeTimeline() {
  const target = useSoundJobStore((s) => s.target);
  const empty = useProjectStore((s) => (s.state?.project.duration ?? 0) === 0);
  return (
    <>
      <LoudnessTargetSelect testId="loudness-target" />
      <SoundJobButton request={{ kind: "timeline", target }} disabled={empty} testId="normalize-timeline">
        {t.soundJobs.normalizeTimeline}
      </SoundJobButton>
      <p className="text-xs text-muted-foreground">{t.soundJobs.normalizeTimelineTip}</p>
    </>
  );
}

function WholeTimeline() {
  const job = useLoudnessStore((s) => s.job);
  const failed = useLoudnessStore((s) => s.failed);
  const result = useLoudnessStore((s) => s.result);
  const projectId = useProjectStore((s) => s.state?.project.id ?? null);
  const revision = useProjectStore((s) => s.state?.revision ?? 0);
  const masterVolume = useProjectStore((s) => s.state?.project.masterVolume ?? 1);
  const l = t.loudness;

  const measurement = result && result.project === projectId ? result.measurement : null;
  const v = measurement ? verdict(measurement, revision) : null;

  if (job) {
    const percent = job.progress === null ? null : Math.floor(job.progress * 100);
    return (
      <div className="grid gap-1.5" data-testid="loudness-measuring">
        <div className="flex justify-between text-xs text-muted-foreground">
          <span>{l.measuring}</span>
          {percent !== null && <span className="tabular-nums">{t.mediaBin.job.percent(percent)}</span>}
        </div>
        <div
          role="progressbar"
          aria-label={l.measuring}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={percent ?? undefined}
          className="h-1.5 overflow-hidden rounded-full bg-muted"
        >
          <div
            className="h-full rounded-full bg-primary transition-[width]"
            style={{ width: `${percent ?? 0}%` }}
          />
        </div>
      </div>
    );
  }

  const measureButton = (
    <Button
      variant="outline"
      size="sm"
      disabled={projectId === null}
      data-testid="loudness-measure"
      onClick={() => void measureLoudness()}
    >
      {measurement ? l.measureAgain : l.measure}
    </Button>
  );

  if (!measurement || !v) {
    return (
      <div className="grid gap-2">
        {failed && (
          <p role="alert" className="text-xs text-destructive" data-testid="loudness-failed">
            {l.failed}
          </p>
        )}
        {measureButton}
      </div>
    );
  }

  const suggested = measurement.suggestedMasterVolume;
  return (
    <div className="grid gap-2" data-testid="loudness-result" data-stale={v.stale ? "true" : "false"}>
      <dl className={cn("grid gap-1", v.stale && "opacity-50")}>
        <Row label={l.integrated} value={formatLufs(measurement.integrated)} />
        <Row label={l.range} value={l.lu(formatLoudness(measurement.range))} />
        <Row
          label={l.truePeakMax}
          value={l.dbtp(formatLoudness(measurement.truePeak))}
          warn={isOverCeiling(measurement.truePeak)}
        />
      </dl>
      <p
        className={cn(
          "text-xs",
          v.kind === "onTarget" ? "text-success" : "text-foreground",
          v.stale && "opacity-50",
        )}
        data-testid="loudness-verdict"
      >
        {verdictText(v)}
      </p>
      {v.stale && (
        <p className="text-xs text-muted-foreground" data-testid="loudness-stale">
          {l.stale}
        </p>
      )}
      {failed && (
        <p role="alert" className="text-xs text-destructive" data-testid="loudness-failed">
          {l.failed}
        </p>
      )}
      {suggested !== null && !v.stale && (
        <>
          <Button
            size="sm"
            data-testid="loudness-set-master"
            onClick={() => void run(commands.setMasterVolume(suggested, "commit"))}
          >
            {l.setMaster}
          </Button>
          {hardLimiting(measurement, masterVolume) && (
            <p className="text-xs text-warning" data-testid="loudness-hard-limiting">
              {l.hardLimiting}
            </p>
          )}
        </>
      )}
      {measureButton}
    </div>
  );
}
