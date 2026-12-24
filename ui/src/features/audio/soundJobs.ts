/**
 * The jobs that measure sound and change it (design `pro-audio.md` §5): normalising the timeline or
 * clips to a loudness target and learning the noise of clips. Rust makes the edit; this starts the
 * job, keeps its progress and says how it ended.
 */
import { create } from "zustand";

import {
  type ClipId,
  commands,
  events,
  type IpcError,
  type JobId,
  type JobProgress_Deserialize,
  type SoundJobReport,
} from "@/bindings";
import { t } from "@/i18n";
import { errorToast, logError } from "@/ipc/errors";
import { waitForJob } from "@/ipc/jobResults";
import { run, useAppStore } from "@/stores/appStore";
import { showToast, type ToastInput } from "@/stores/toastStore";

import type { LoudnessTarget } from "./audioFx";
import { formatLufs, ON_TARGET_LU } from "./loudness";

export type SoundJobRequest =
  | { kind: "timeline"; target: LoudnessTarget }
  | { kind: "clips"; clips: ClipId[]; target: LoudnessTarget }
  | { kind: "noise"; clips: ClipId[] };

type SoundJobState = {
  /** The running job; `progress` is 0..=1, `null` until the first `job-progress`. */
  job: { id: JobId; request: SoundJobRequest; progress: number | null } | null;
  /** The loudness target the panels offer. */
  target: LoudnessTarget;
};

export const useSoundJobStore = create<SoundJobState>()(() => ({ job: null, target: -14 }));

/** `soundJobReport`s by job, kept until the job's `jobFinished` is handled. */
const reports = new Map<JobId, SoundJobReport>();

/** The report arrives just before its job's `jobFinished`. */
export function rememberSoundReport(report: SoundJobReport): void {
  reports.set(report.jobId, report);
}

export function soundJobProgress(event: JobProgress_Deserialize): void {
  const { job } = useSoundJobStore.getState();
  if (job?.id !== event.jobId) return;
  useSoundJobStore.setState({ job: { ...job, progress: event.progress ?? null } });
}

const failedTitle = (request: SoundJobRequest): string =>
  request.kind === "noise" ? t.soundJobs.noiseFailed : t.soundJobs.normalizeFailed;

/** What to say about a finished job. */
export function soundJobToast(request: SoundJobRequest, report: SoundJobReport): ToastInput {
  const s = t.soundJobs;
  if (request.kind === "timeline") {
    const integrated = report.integrated ?? null;
    if (integrated === null) return { tone: "info", text: s.silent };
    const text = s.reached(formatLufs(integrated));
    return Math.abs(integrated - request.target) <= ON_TARGET_LU
      ? { tone: "success", text }
      : { tone: "info", text, detail: s.notReached(formatLufs(request.target)) };
  }
  const { changed, skipped, limited } = report;
  if (changed === 0)
    return { tone: "info", text: request.kind === "noise" ? s.noNoiseFound : s.nothingToNormalize };
  const text = request.kind === "noise" ? s.noiseReduced(changed) : s.clipsNormalized(changed);
  const details = [
    ...(skipped > 0 ? [request.kind === "noise" ? s.withoutPause(skipped) : s.withoutSound(skipped)] : []),
    ...(request.kind === "clips" && limited > 0 ? [s.limited(limited)] : []),
  ];
  return { tone: "success", text, ...(details.length > 0 && { detail: details.join(" ") }) };
}

/** The end of a job. */
export function finishSoundJob(id: JobId, request: SoundJobRequest, error: IpcError | null): void {
  const report = reports.get(id);
  reports.delete(id);
  if (useSoundJobStore.getState().job?.id === id) useSoundJobStore.setState({ job: null });
  if (error) {
    if (error.kind === "cancelled") return;
    logError(error);
    showToast(errorToast(error, failedTitle(request)));
  } else if (report) {
    showToast(soundJobToast(request, report));
  }
}

const start = (request: SoundJobRequest): Promise<JobId> => {
  switch (request.kind) {
    case "timeline":
      return commands.normalizeLoudness(request.target);
    case "clips":
      return commands.normalizeClips(request.clips, request.target);
    case "noise":
      return commands.reduceNoise(request.clips);
  }
};

/** Starts a job unless one runs; a refusal becomes a toast. */
export async function startSoundJob(request: SoundJobRequest): Promise<void> {
  if (useSoundJobStore.getState().job) return;
  let id: JobId;
  try {
    id = await start(request);
  } catch (error) {
    logError(error);
    showToast(errorToast(error, failedTitle(request)));
    return;
  }
  useSoundJobStore.setState({ job: { id, request, progress: null } });
  void waitForJob(id).then(({ error }) => finishSoundJob(id, request, error));
}

export function cancelSoundJob(): void {
  const { job } = useSoundJobStore.getState();
  if (job) void run(commands.cancelJob(job.id));
}

/** Feeds the job events into this store. Returns a cleanup function. */
export function startSoundJobSync(): () => void {
  const subscriptions = [
    events.jobProgress.listen((e) => soundJobProgress(e.payload)),
    events.soundJobReport.listen((e) => rememberSoundReport(e.payload)),
  ];
  for (const subscription of subscriptions) {
    subscription.catch(useAppStore.getState().reportError);
  }
  return () => {
    for (const subscription of subscriptions) {
      void subscription.then((stop) => stop()).catch(() => undefined);
    }
  };
}
