/**
 * The *Silences* mode of the captions panel (F3.12; design `speech-tools.md` §2, §6.1): the
 * running analysis, the settings (kept for the session), the pauses Rust found with them and the
 * ones the user keeps. Rust holds the analysis itself and says when it no longer fits (`stale`).
 */
import { create } from "zustand";

import {
  commands,
  type IpcError,
  type JobId,
  type JobProgress_Deserialize,
  type SilenceAnalysisReport,
  type Time,
  type TimeRange,
  type TrackId,
} from "@/bindings";
import { t } from "@/i18n";
import { errorToast, isIpcError, logError } from "@/ipc/errors";
import { waitForJob } from "@/ipc/jobResults";
import { coalesced } from "@/ipc/projectQuery";
import { secondsToFlicks } from "@/lib/time";
import { run } from "@/stores/appStore";
import { showToast } from "@/stores/toastStore";

export type SilenceJob = {
  id: JobId;
  /** 0..=1, `null` until the first `job-progress`. */
  progress: number | null;
  cancelling: boolean;
};

type SilenceState = {
  job: SilenceJob | null;
  /** The last finished analysis; a new object for every run. */
  analysis: { track: TrackId; suggestedDb: number } | null;
  /** The user's threshold; `null` follows the suggestion. */
  thresholdDb: number | null;
  minSilence: Time;
  padding: Time;
  /** The pauses found with the settings, in time order; `null` until the first answer. */
  ranges: readonly TimeRange[] | null;
  /**
   * Pauses the user unchecked, as they were then. A found pause that overlaps one stays
   * unchecked, so moving a slider never brings a kept pause back.
   */
  kept: readonly TimeRange[];
  /** The timeline no longer sounds as it was analysed. */
  stale: boolean;
  /** How many pauses the last removal cut, until the analysis fits again (undo) or is redone. */
  removed: number | null;
};

const NO_RESULT = { analysis: null, ranges: null, kept: [], stale: false, removed: null } as const;

export const useSilenceStore = create<SilenceState>()(() => ({
  ...NO_RESULT,
  job: null,
  thresholdDb: null,
  minSilence: secondsToFlicks(0.5),
  padding: secondsToFlicks(0.1),
}));

/** The threshold in use: the user's, else the suggested one. */
export const thresholdOf = (s: Pick<SilenceState, "thresholdDb" | "analysis">): number =>
  s.thresholdDb ?? s.analysis?.suggestedDb ?? FALLBACK_THRESHOLD_DB;

/** Rust's own fallback for a track without a measurable level. */
const FALLBACK_THRESHOLD_DB = -45;

// ── Which pauses go ───────────────────────────────────────────────────────────────────────────

const overlaps = (a: TimeRange, b: TimeRange) => a.start < b.end && b.start < a.end;

/** Whether `range` is cut by *Remove*. */
export const isChecked = (range: TimeRange, kept: readonly TimeRange[]): boolean =>
  !kept.some((each) => overlaps(each, range));

export function setChecked(range: TimeRange, checked: boolean): void {
  useSilenceStore.setState(({ kept }) => ({
    kept: checked ? kept.filter((each) => !overlaps(each, range)) : [...kept, range],
  }));
}

export function setAllChecked(checked: boolean): void {
  useSilenceStore.setState(({ ranges }) => ({ kept: checked ? [] : (ranges ?? []) }));
}

// ── Settings and detection ────────────────────────────────────────────────────────────────────

const detection = coalesced(async () => {
  const state = useSilenceStore.getState();
  const { analysis, minSilence, padding } = state;
  if (!analysis) return;
  // An answer for an analysis that was replaced or dropped meanwhile is ignored.
  const current = () => useSilenceStore.getState().analysis === analysis;
  try {
    const ranges = await commands.detectSilences({ thresholdDb: thresholdOf(state), minSilence, padding });
    if (current()) useSilenceStore.setState({ ranges, stale: false, removed: null });
  } catch (error) {
    if (!current()) return;
    if (isIpcError(error) && error.kind === "stale") useSilenceStore.setState({ stale: true });
    else logError(error);
  }
});

/** Asks for the pauses again (once per frame): new settings, or the project changed. */
export const detectAgain = (): void => detection.trigger();

export function changeSettings(
  settings: Partial<Pick<SilenceState, "thresholdDb" | "minSilence" | "padding">>,
): void {
  useSilenceStore.setState(settings);
  detectAgain();
}

// ── Analysis ──────────────────────────────────────────────────────────────────────────────────

/** `silenceAnalysisReport`s by job, kept until the job's `jobFinished` is handled. */
const reports = new Map<JobId, SilenceAnalysisReport>();

/** Fed by `captionSync`: the report arrives just before the job's `jobFinished`. */
export function rememberSilenceReport(report: SilenceAnalysisReport): void {
  reports.set(report.jobId, report);
}

/** Fed by `captionSync`: progress of the running analysis (other jobs are ignored). */
export function silenceProgress(event: JobProgress_Deserialize): void {
  const { job } = useSilenceStore.getState();
  if (job?.id !== event.jobId) return;
  useSilenceStore.setState({ job: { ...job, progress: event.progress ?? null } });
}

/** Another project was opened: its predecessor's pauses are of no use. The lengths stay. */
export function forgetSilences(): void {
  useSilenceStore.setState({ ...NO_RESULT, thresholdDb: null });
}

function startErrorText(error: unknown): string {
  const ts = t.captions.silences;
  if (!isIpcError(error)) return t.errors.unknown;
  if (error.kind === "busy") return ts.busy;
  if (error.kind === "invalidEdit") return ts.invalid;
  return t.errors.kinds[error.kind];
}

/** Starts listening for the pauses of `track`; an immediate failure becomes a toast. */
export async function startAnalysis(track: TrackId): Promise<void> {
  if (useSilenceStore.getState().job) return;
  let id: JobId;
  try {
    id = await commands.startSilenceAnalysis(track);
  } catch (error) {
    logError(error);
    showToast({ tone: "error", text: t.captions.silences.failed, detail: startErrorText(error) });
    return;
  }
  useSilenceStore.setState({ job: { id, progress: null, cancelling: false } });
  void waitForJob(id).then(({ error }) => finishAnalysis(id, error));
}

/** Cancels the running analysis; its `jobFinished` (`cancelled`) ends it without a toast. */
export function cancelAnalysis(): void {
  const { job } = useSilenceStore.getState();
  if (!job || job.cancelling) return;
  useSilenceStore.setState({ job: { ...job, cancelling: true } });
  void run(commands.cancelJob(job.id));
}

/** The end of an analysis: the pauses are asked for, or the failure is shown. */
export function finishAnalysis(id: JobId, error: IpcError | null): void {
  const report = reports.get(id);
  reports.delete(id);
  const { job, analysis, thresholdDb } = useSilenceStore.getState();
  if (job?.id === id) useSilenceStore.setState({ job: null });
  if (error) {
    if (error.kind !== "cancelled") showToast(errorToast(error, t.captions.silences.failed));
    return;
  }
  if (!report) return;
  const { track } = report;
  useSilenceStore.setState({
    ...NO_RESULT,
    analysis: { track, suggestedDb: report.suggestedThresholdDb ?? FALLBACK_THRESHOLD_DB },
    // A threshold tuned for this track survives analysing it again, not a change of the track.
    thresholdDb: analysis && analysis.track !== track ? null : thresholdDb,
  });
  detectAgain();
}

// ── Removal ───────────────────────────────────────────────────────────────────────────────────

/** Cuts `ranges` out in one undo step (`removeSilences`). */
export async function removeSilences(ranges: readonly TimeRange[], cutMain: boolean): Promise<void> {
  if (ranges.length === 0) return;
  try {
    await commands.removeSilences([...ranges], cutMain);
    useSilenceStore.setState({ removed: ranges.length });
  } catch (error) {
    if (isIpcError(error) && error.kind === "stale") {
      useSilenceStore.setState({ stale: true });
      return;
    }
    logError(error);
    showToast(errorToast(error, t.captions.silences.removeFailed));
  }
}
