/**
 * The *Silences* mode of the captions panel (F3.12; design `speech-tools.md` §2): find the pauses
 * of a speech track, tune what counts as one, uncheck the ones to keep and cut the rest in one
 * undo step. The checked pauses are shaded on the timeline.
 */
import { AudioLines, Scissors } from "lucide-react";
import { memo, type ReactNode, useEffect, useId, useMemo } from "react";

import type { TimeRange } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Slider } from "@/components/ui/slider";
import { CheckField, NumberField, ResetButton } from "@/features/inspector/fields";
import { formatDecimal } from "@/features/inspector/transformValues";
import { clamp, parseNumber } from "@/features/inspector/values";
import { InlineJobProgress } from "@/features/jobs/InlineJobProgress";
import { t } from "@/i18n";
import { FLICKS_PER_SECOND, formatClipDuration, formatTenths, secondsToFlicks } from "@/lib/time";
import { cn } from "@/lib/utils";
import { useCutPreview } from "@/stores/cutPreviewStore";
import { seekTo } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";

import {
  cancelAnalysis,
  changeSettings,
  detectAgain,
  isChecked,
  removeSilences,
  setAllChecked,
  setChecked,
  startAnalysis,
  thresholdOf,
  useSilenceStore,
} from "./silenceStore";
import { type SpeechScope, useSpeechScope } from "./speechScope";
import { SpeechScopeFields } from "./SpeechScopeFields";

const ts = t.captions.silences;

export function SilencesView() {
  const speech = useSpeechScope();
  const job = useSilenceStore((s) => s.job);
  const analysis = useSilenceStore((s) => s.analysis);
  const { scope } = speech;
  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-y-auto">
      <div className="flex shrink-0 flex-col gap-2 border-b p-3">
        <SpeechScopeFields {...speech} />
        {job && (
          <InlineJobProgress
            label={ts.analysing}
            progress={job.progress}
            cancelling={job.cancelling}
            onCancel={cancelAnalysis}
            testId="silences-progress"
          />
        )}
      </div>
      {!job &&
        scope &&
        (analysis?.track === scope.track ? <Review scope={scope} /> : <Intro track={scope.track} />)}
    </div>
  );
}

function Intro({ track }: { track: string }) {
  return (
    <div className="flex flex-1 flex-col items-center justify-center gap-2 p-6 text-center text-muted-foreground">
      <AudioLines className="size-8 opacity-60" aria-hidden />
      <p className="text-xs">{ts.intro}</p>
      <Button
        size="sm"
        className="mt-2"
        data-testid="silences-analyse"
        onClick={() => void startAnalysis(track)}
      >
        {ts.analyse}
      </Button>
    </div>
  );
}

const NO_RANGES: readonly TimeRange[] = [];

function Review({ scope }: { scope: SpeechScope }) {
  const found = useSilenceStore((s) => s.ranges);
  const kept = useSilenceStore((s) => s.kept);
  const stale = useSilenceStore((s) => s.stale);
  const removed = useSilenceStore((s) => s.removed);
  const ranges = found ?? NO_RANGES;
  const checked = useMemo(() => ranges.filter((range) => isChecked(range, kept)), [ranges, kept]);
  const usable = !stale && removed === null;
  useCutPreview(usable ? checked : NO_RANGES);

  // Another edit can make the analysis stale, and undoing it makes it fit again.
  useEffect(() => {
    detectAgain();
    return useProjectStore.subscribe((s, previous) => {
      if (s.state?.project !== previous.state?.project) detectAgain();
    });
  }, []);

  if (!usable) {
    return (
      <div className="flex min-h-0 flex-1 flex-col">
        <div className="flex shrink-0 flex-col gap-2 p-3" data-testid="silences-stale">
          <p role="status" className="text-xs">
            {removed === null ? ts.stale : ts.removed(removed)}
          </p>
          <Button
            size="xs"
            variant="outline"
            data-testid="silences-analyse-again"
            onClick={() => void startAnalysis(scope.track)}
          >
            {ts.analyseAgain}
          </Button>
        </div>
        {removed === null && <PauseList ranges={ranges} kept={kept} disabled />}
      </div>
    );
  }

  const saved = checked.reduce((sum, range) => sum + (range.end - range.start), 0);
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex shrink-0 flex-col gap-2 border-b p-3">
        <Settings />
        <Button
          size="xs"
          disabled={checked.length === 0}
          data-testid="silences-remove"
          onClick={() => void removeSilences(checked, scope.cutMain)}
        >
          <Scissors aria-hidden />
          {checked.length === 0 ? ts.removeNone : ts.remove(checked.length, formatTenths(saved))}
        </Button>
        {found !== null &&
          (ranges.length === 0 ? (
            <p className="text-xs text-muted-foreground" data-testid="silences-none">
              {ts.nothing}
            </p>
          ) : (
            <div className="text-xs">
              <CheckField
                label={ts.selected(checked.length, ranges.length)}
                checked={checked.length > 0}
                mixed={checked.length > 0 && checked.length < ranges.length}
                testId="silences-all"
                onChange={() => setAllChecked(checked.length < ranges.length)}
              />
            </div>
          ))}
      </div>
      <PauseList ranges={ranges} kept={kept} />
    </div>
  );
}

const MILLISECOND = FLICKS_PER_SECOND / 1000;
const formatInteger = (value: number) => formatDecimal(value, 0);

function Settings() {
  const threshold = useSilenceStore(thresholdOf);
  const tuned = useSilenceStore((s) => s.thresholdDb !== null);
  const minSilence = useSilenceStore((s) => s.minSilence);
  const padding = useSilenceStore((s) => s.padding);
  return (
    <div className="flex flex-col gap-1">
      <Setting
        label={ts.threshold}
        hint={ts.thresholdHint}
        value={threshold}
        range={[-80, -10]}
        sliderRange={[-80, -10]}
        step={1}
        unit="dB"
        testId="silences-threshold"
        onChange={(thresholdDb) => changeSettings({ thresholdDb })}
        action={
          <ResetButton
            label={ts.suggested}
            disabled={!tuned}
            onClick={() => changeSettings({ thresholdDb: null })}
          />
        }
      />
      <Setting
        label={ts.minimum}
        hint={ts.minimumHint}
        value={Math.round(minSilence / MILLISECOND)}
        range={[100, 10_000]}
        sliderRange={[100, 3000]}
        step={50}
        unit="ms"
        testId="silences-minimum"
        onChange={(ms) => changeSettings({ minSilence: secondsToFlicks(ms / 1000) })}
      />
      <Setting
        label={ts.padding}
        hint={ts.paddingHint}
        value={Math.round(padding / MILLISECOND)}
        range={[0, 1000]}
        sliderRange={[0, 500]}
        step={10}
        unit="ms"
        testId="silences-padding"
        onChange={(ms) => changeSettings({ padding: secondsToFlicks(ms / 1000) })}
      />
    </div>
  );
}

/** One setting on a row: the slider covers the useful part of what can be typed. */
function Setting({
  label,
  hint,
  value,
  range,
  sliderRange,
  step,
  unit,
  testId,
  onChange,
  action,
}: {
  label: string;
  hint: string;
  value: number;
  range: readonly [number, number];
  sliderRange: readonly [number, number];
  step: number;
  unit: string;
  testId: string;
  onChange: (value: number) => void;
  action?: ReactNode;
}) {
  const id = useId();
  return (
    <div className="flex items-center gap-2" title={hint}>
      <label htmlFor={id} className="w-20 shrink-0 text-xs text-muted-foreground">
        {label}
      </label>
      <Slider
        aria-label={label}
        data-testid={`${testId}-slider`}
        className="min-w-0 flex-1"
        min={sliderRange[0]}
        max={sliderRange[1]}
        step={step}
        value={[clamp(value, ...sliderRange)]}
        onValueChange={([next]) => {
          if (next !== undefined) onChange(next);
        }}
      />
      <div className="flex w-6 shrink-0 justify-center">{action}</div>
      <NumberField
        id={id}
        className="w-20 [&_input]:pr-7"
        value={value}
        format={formatInteger}
        parse={(text) => {
          const typed = parseNumber(text);
          return typed === null ? null : clamp(Math.round(typed), ...range);
        }}
        unit={unit}
        testId={testId}
        onCommit={onChange}
      />
    </div>
  );
}

function PauseList({
  ranges,
  kept,
  disabled = false,
}: {
  ranges: readonly TimeRange[];
  kept: readonly TimeRange[];
  disabled?: boolean;
}) {
  if (ranges.length === 0) return null;
  return (
    <ol
      aria-label={ts.list}
      className={cn("min-h-32 flex-1 overflow-y-auto", disabled && "opacity-50")}
      inert={disabled}
      data-testid="silences-list"
    >
      {ranges.map((range) => (
        <PauseRow
          key={`${range.start}:${range.end}`}
          start={range.start}
          end={range.end}
          checked={isChecked(range, kept)}
        />
      ))}
    </ol>
  );
}

/** How far before a pause a click on it goes, to hear what surrounds the cut. */
const LEAD_IN = FLICKS_PER_SECOND;

const PauseRow = memo(function PauseRow({ start, end, checked }: TimeRange & { checked: boolean }) {
  const time = formatTenths(start);
  return (
    <li
      className="flex h-7 items-center gap-2 px-3 text-xs [contain-intrinsic-size:auto_1.75rem] [content-visibility:auto] hover:bg-accent/60"
      data-testid="silences-row"
      data-checked={checked}
    >
      <input
        type="checkbox"
        aria-label={ts.pauseAt(time)}
        className="size-3.5 shrink-0 accent-primary focus-visible:outline-2 focus-visible:outline-ring"
        checked={checked}
        onChange={(event) => setChecked({ start, end }, event.target.checked)}
      />
      <button
        type="button"
        title={ts.play}
        className="flex min-w-0 flex-1 items-center justify-between gap-2 self-stretch text-left tabular-nums focus-visible:outline-2 focus-visible:outline-ring"
        onClick={() => seekTo(Math.max(0, start - LEAD_IN), "exact")}
      >
        <span className={cn(!checked && "text-muted-foreground")}>{time}</span>
        <span className="text-muted-foreground">{formatClipDuration(end - start)}</span>
      </button>
    </li>
  );
});
