/**
 * Beats (F3.20, F3.21; design `beats.md` §2, §7): the running beat detection, how to cut to the
 * beat (kept for the session), and the edits, each one undo step in Rust.
 */
import { create } from "zustand";

import {
  type BeatCutMode,
  type BeatCutReport,
  type BeatDetectionReport,
  type ClipId,
  type ClipView_Serialize,
  commands,
  type IpcError,
  type JobId,
  type JobProgress_Deserialize,
  type ProjectView_Serialize,
  type TrackId,
  type TrackView_Serialize,
} from "@/bindings";
import { BEAT_MARKER_COLOR } from "@/features/timeline/beatMarker";
import { t } from "@/i18n";
import { errorToast, isIpcError, logError } from "@/ipc/errors";
import { waitForJob } from "@/ipc/jobResults";
import { FLICKS_PER_SECOND } from "@/lib/time";
import { run } from "@/stores/appStore";
import { showToast, type ToastInput } from "@/stores/toastStore";

export type BeatJob = {
  id: JobId;
  /** 0..=1, `null` until the first `job-progress`. */
  progress: number | null;
  cancelling: boolean;
};

type BeatState = {
  job: BeatJob | null;
  mode: BeatCutMode;
  /** A cut on every `every`-th beat. */
  every: number;
  /** The beat to count from, `0..every`. */
  offset: number;
};

export const useBeatStore = create<BeatState>()(() => ({ job: null, mode: "shorten", every: 4, offset: 0 }));

/** The steps offered, in beats. */
export const EVERY = [1, 2, 4, 8, 16] as const;

export const setMode = (mode: BeatCutMode): void => useBeatStore.setState({ mode });
export const setOffset = (offset: number): void => useBeatStore.setState({ offset });
/** Another step; the beat to count from stays inside it. */
export const setEvery = (every: number): void =>
  useBeatStore.setState(({ offset }) => ({ every, offset: offset % every }));

// ── What the beats of a clip and a track are (pure) ───────────────────────────────────────────

/** The times of the beat markers of `clip`, from its start. */
export const clipBeats = (clip: Pick<ClipView_Serialize, "markers">): number[] =>
  clip.markers.filter((marker) => marker.color === BEAT_MARKER_COLOR).map((marker) => marker.time);

/** How many beat markers the clips of `track` have. */
export const trackBeats = (track: Pick<TrackView_Serialize, "clips">): number =>
  track.clips.reduce((sum, clip) => sum + clipBeats(clip).length, 0);

/** The tempo of `beats` (sorted times): the median distance, in whole beats per minute. */
export function tempoOf(beats: readonly number[]): number | null {
  const steps = beats.slice(1).map((beat, i) => beat - (beats[i] ?? 0));
  steps.sort((a, b) => a - b);
  const middle = steps[Math.floor(steps.length / 2)];
  return middle ? Math.round((60 * FLICKS_PER_SECOND) / middle) : null;
}

/**
 * Whether clips can be shortened to the beats of `track`: not when the music is on the main track
 * itself or linked to a clip there, as it would be cut or moved along (Rust refuses it).
 */
export function canShorten(
  project: Pick<ProjectView_Serialize, "tracks" | "mainTrack">,
  track: Pick<TrackView_Serialize, "id" | "clips">,
): boolean {
  if (track.id === project.mainTrack) return false;
  const main = project.tracks.find((each) => each.id === project.mainTrack);
  const links = new Set(main?.clips.flatMap((clip) => clip.link ?? []));
  return !track.clips.some((clip) => clip.link != null && links.has(clip.link));
}

// ── Detection ─────────────────────────────────────────────────────────────────────────────────

/** `beatDetectionReport`s by job, kept until the job's `jobFinished` is handled. */
const reports = new Map<JobId, BeatDetectionReport>();

/** Fed by `beatSync`: the report arrives just before the job's `jobFinished`. */
export function rememberBeatReport(report: BeatDetectionReport): void {
  reports.set(report.jobId, report);
}

/** Fed by `beatSync`: progress of the running detection (other jobs are ignored). */
export function beatProgress(event: JobProgress_Deserialize): void {
  const { job } = useBeatStore.getState();
  if (job?.id !== event.jobId) return;
  useBeatStore.setState({ job: { ...job, progress: event.progress ?? null } });
}

/** Looks for the beats of `clip`; an immediate failure becomes a toast. */
export async function detectBeats(clip: ClipId): Promise<void> {
  if (useBeatStore.getState().job) return;
  let id: JobId;
  try {
    id = await commands.startBeatDetection(clip);
  } catch (error) {
    logError(error);
    showToast(errorToast(error, t.inspector.beats.failed));
    return;
  }
  useBeatStore.setState({ job: { id, progress: null, cancelling: false } });
  void waitForJob(id).then(({ error }) => finishDetection(id, error));
}

/** Cancels the running detection; its `jobFinished` (`cancelled`) ends it without a toast. */
export function cancelDetection(): void {
  const { job } = useBeatStore.getState();
  if (!job || job.cancelling) return;
  useBeatStore.setState({ job: { ...job, cancelling: true } });
  void run(commands.cancelJob(job.id));
}

/** The end of a detection: what was found, nothing after a cancel, else the failure. */
export function finishDetection(id: JobId, error: IpcError | null): void {
  const tb = t.inspector.beats;
  const report = reports.get(id);
  reports.delete(id);
  if (useBeatStore.getState().job?.id === id) useBeatStore.setState({ job: null });
  if (error) {
    if (error.kind === "stale") showToast({ tone: "error", text: tb.failed, detail: tb.clipChanged });
    else if (error.kind !== "cancelled") showToast(errorToast(error, tb.failed));
    return;
  }
  if (!report) return;
  if (report.beats === 0) showToast({ tone: "info", text: tb.none, detail: tb.noneHint });
  else {
    const bpm = report.bpm == null ? undefined : tb.tempo(Math.round(report.bpm));
    showToast({ tone: "success", text: tb.found(report.beats), detail: bpm });
  }
}

/** Removes the beat markers of `clip`. */
export const clearBeats = (clip: ClipId): Promise<unknown> => run(commands.clearBeats(clip));

// ── Cutting ───────────────────────────────────────────────────────────────────────────────────

export function cutToast(report: BeatCutReport): ToastInput {
  const tb = t.inspector.beats;
  return {
    tone: report.tooShort > 0 ? "info" : "success",
    text: tb.cuts(report.cuts),
    detail: report.tooShort > 0 ? tb.tooShort(report.tooShort) : undefined,
  };
}

/** Cuts the main track to the beats of `track` with the settings of the store. */
export async function cutToBeats(track: TrackId, mode: BeatCutMode): Promise<void> {
  const { every, offset } = useBeatStore.getState();
  try {
    showToast(cutToast(await commands.cutToBeats({ track, every, offset }, mode)));
  } catch (error) {
    logError(error);
    const tb = t.inspector.beats;
    if (isIpcError(error) && error.kind === "invalidEdit")
      showToast({ tone: "info", text: tb.nothingToCut, detail: tb.nothingToCutHint });
    else showToast(errorToast(error, tb.cutFailed));
  }
}
