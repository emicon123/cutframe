/**
 * Video upscaling (F4.05, design `video-upscaling.md` §7): the running job (at most one) with its
 * remaining time, the result as a toast, and switching between the original and the enhanced picture.
 * What a clip has arrives with the project (`ClipView.upscale`); every result is one undo step in Rust.
 */
import { create } from "zustand";

import {
  type ClipId,
  commands,
  events,
  type IpcError,
  type JobId,
  type JobProgress_Deserialize,
} from "@/bindings";
import type { InspectorItem } from "@/features/inspector/sections";
import { t } from "@/i18n";
import { errorToast, isIpcError, logError } from "@/ipc/errors";
import { waitForJob } from "@/ipc/jobResults";
import { FLICKS_PER_SECOND } from "@/lib/time";
import { run, useAppStore } from "@/stores/appStore";
import { useJobStore } from "@/stores/jobStore";
import { showToast } from "@/stores/toastStore";

/** Time spent working, without the waits for playback, edits and exports. */
type WorkClock = {
  /** The progress it started at. */
  from: number;
  /** Milliseconds up to `since`. */
  spent: number;
  /** Running since then; `null` while the job waits. */
  since: number | null;
};

export type UpscaleJob = {
  id: JobId;
  /** The clip it works on: only its inspector shows the progress. */
  clip: ClipId;
  /** 0..=1, `null` until the first `job-progress` with a value. */
  progress: number | null;
  cancelling: boolean;
  /** Something plays, is edited or exported, so the job stands still. */
  waiting: boolean;
  /** Estimated milliseconds of work left, `null` while too little is done to tell. */
  left: number | null;
  clock: WorkClock | null;
};

export const useUpscaleStore = create<{ job: UpscaleJob | null }>()(() => ({ job: null }));

/** The longest used source range and the spare time around it (`src-tauri/src/upscale.rs`). */
const MAX_RANGE = 5 * 60 * FLICKS_PER_SECOND;
const SPARE = FLICKS_PER_SECOND;

/** No remaining time before this part of the work is done. */
const ESTIMATE_FROM = 0.05;

/** Clips of video files, and freeze frames of them; not looping stickers. */
export function canUpscale(item: InspectorItem): boolean {
  const { source, visual } = item.clip;
  const film = source.kind === "freeze" || (source.kind === "media" && source.loopLen == null);
  return visual != null && film && item.media?.kind === "video";
}

/** The media time the clip shows. */
function usedRange({ clip }: InspectorItem): [start: number, end: number] {
  const { source } = clip;
  const start = source.kind === "media" ? source.sourceIn : source.kind === "freeze" ? source.sourceTime : 0;
  return [start, clip.sourceEnd ?? start];
}

/** Why `item` cannot be upscaled now, or `null` when it can. */
export function upscaleDisabledReason(item: InspectorItem, job: UpscaleJob | null): string | null {
  const tr = t.inspector.upscale;
  if (job) return tr.busy;
  if (item.track.locked) return t.errors.kinds.trackLocked;
  if (item.media?.status === "offline") return t.inspector.faceBlur.offline;
  const [start, end] = usedRange(item);
  if (!item.media?.upscale || end - start > MAX_RANGE) return tr.unavailable;
  return null;
}

/** About how many bytes the file of a run for `item` takes. */
export function estimatedBytes(item: InspectorItem): number {
  const [start, end] = usedRange(item);
  const length = Math.min(end + SPARE, item.media?.duration ?? Infinity) - Math.max(start - SPARE, 0);
  return ((item.media?.upscale?.bytesPerMinute ?? 0) * Math.max(0, length)) / (60 * FLICKS_PER_SECOND);
}

const spentAt = (clock: WorkClock, now: number): number =>
  clock.spent + (clock.since === null ? 0 : now - clock.since);

/** Fed by `startUpscaleSync`: progress of the running job (other jobs are ignored). */
export function upscaleProgress(event: JobProgress_Deserialize, now = performance.now()): void {
  const { job } = useUpscaleStore.getState();
  if (job?.id !== event.jobId) return;
  const progress = event.progress ?? null;
  if (progress === null) return;
  const clock = job.clock ?? { from: progress, spent: 0, since: job.waiting ? null : now };
  const done = progress - clock.from;
  const left = progress >= ESTIMATE_FROM && done > 0 ? (spentAt(clock, now) * (1 - progress)) / done : null;
  useUpscaleStore.setState({ job: { ...job, progress, clock, left } });
}

/** Fed by `startUpscaleSync`: the job stands still or goes on; the clock counts only the work. */
export function upscaleWaiting(waiting: boolean, now = performance.now()): void {
  const { job } = useUpscaleStore.getState();
  if (!job || job.waiting === waiting) return;
  const clock = job.clock && { ...job.clock, spent: spentAt(job.clock, now), since: waiting ? null : now };
  useUpscaleStore.setState({ job: { ...job, waiting, clock } });
}

/** Takes over from the job list whether the running job waits. */
function followJobList(): void {
  const { job } = useUpscaleStore.getState();
  const listed = job && useJobStore.getState().jobs.find((each) => each.id === job.id);
  if (listed) upscaleWaiting(listed.state !== "running");
}

function upscaleFailed(error: unknown): void {
  const tr = t.inspector.upscale;
  const toast = errorToast(error, tr.failed);
  const kind = isIpcError(error) ? error.kind : null;
  if (kind === "unavailable") toast.detail = tr.unavailable;
  if (kind === "busy") toast.detail = tr.busy;
  if (kind === "stale") toast.detail = t.inspector.framing.clipChanged;
  showToast(toast);
}

/** Makes the video that `clip` shows larger, in the background. */
export async function startUpscale(clip: ClipId): Promise<void> {
  if (useUpscaleStore.getState().job) return;
  let id: JobId;
  try {
    id = await commands.startUpscale(clip);
  } catch (error) {
    logError(error);
    upscaleFailed(error);
    return;
  }
  useUpscaleStore.setState({
    job: { id, clip, progress: null, cancelling: false, waiting: false, left: null, clock: null },
  });
  followJobList();
  void waitForJob(id).then(({ error }) => finishUpscale(id, error));
}

/** Cancels the running job; its `jobFinished` (`cancelled`) ends it without a toast. */
export function cancelUpscale(): void {
  const { job } = useUpscaleStore.getState();
  if (!job || job.cancelling) return;
  useUpscaleStore.setState({ job: { ...job, cancelling: true } });
  void run(commands.cancelJob(job.id));
}

/** The end of a job: done, nothing after a cancel, else the failure. */
export function finishUpscale(id: JobId, error: IpcError | null): void {
  if (useUpscaleStore.getState().job?.id === id) useUpscaleStore.setState({ job: null });
  if (!error) showToast({ tone: "success", text: t.inspector.upscale.done });
  else if (error.kind !== "cancelled") upscaleFailed(error);
}

/** Feeds the events of the job into this state. Start it once from `App`; returns the cleanup. */
export function startUpscaleSync(): () => void {
  const progress = events.jobProgress.listen((e) => upscaleProgress(e.payload));
  progress.catch(useAppStore.getState().reportError);
  const stopList = useJobStore.subscribe(followJobList);
  return () => {
    stopList();
    void progress.then((stop) => stop()).catch(() => undefined);
  };
}
