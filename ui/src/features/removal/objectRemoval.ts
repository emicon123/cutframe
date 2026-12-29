/**
 * Object removal (F4.03, design `object-removal.md` §7): the running job (at most one), the size of the
 * replaced area, the result as a toast, and showing a removed object again. What was removed arrives
 * with the project (`ClipView.removals`); every result is one undo step in Rust.
 */
import { create } from "zustand";

import {
  type ClipId,
  type ClipRemovalView_Serialize,
  commands,
  events,
  type IpcError,
  type JobId,
  type JobProgress_Deserialize,
  type ObjectRemovalReport,
  type TrackedRegionId,
} from "@/bindings";
import type { InspectorItem } from "@/features/inspector/sections";
import { t } from "@/i18n";
import { errorToast, isIpcError, logError } from "@/ipc/errors";
import { waitForJob } from "@/ipc/jobResults";
import { run, useAppStore } from "@/stores/appStore";
import { showToast, type ToastInput } from "@/stores/toastStore";

export type RemovalJob = {
  id: JobId;
  /** The clip it works on: only its inspector shows the progress. */
  clip: ClipId;
  /** 0..=1, `null` until the first `job-progress`. */
  progress: number | null;
  cancelling: boolean;
};

/** How much larger than the tracked box the replaced area is on every side. */
export const AREAS = { tight: 0, normal: 0.1, wide: 0.25, widest: 0.5 } as const;
export type RemovalArea = keyof typeof AREAS;
export const AREA_NAMES = Object.keys(AREAS) as readonly RemovalArea[];

/** From this part on that no frame of the video shows, the result says that it was made up. */
const MADE_UP_NOTICE = 0.25;

export const useRemovalStore = create<{ job: RemovalJob | null; area: RemovalArea }>()(() => ({
  job: null,
  area: "normal",
}));

/** Why nothing can be removed from `item` now, or `null` when it can. */
export function removalDisabledReason(item: InspectorItem, job: RemovalJob | null): string | null {
  if (job) return t.inspector.removal.busy;
  if (item.track.locked) return t.errors.kinds.trackLocked;
  if (item.media?.status === "offline") return t.inspector.faceBlur.offline;
  return null;
}

/** The name a removed object shows: that of the tracked object it was made from. */
export const removalLabel = (removal: ClipRemovalView_Serialize): string =>
  removal.name?.trim() || t.inspector.tracking.defaultNames.object(removal.number);

/** Reports by job, kept until the job's `jobFinished` is handled. */
const reports = new Map<JobId, ObjectRemovalReport>();

/** Fed by `startRemovalSync`: the report arrives just before the job's `jobFinished`. */
export function rememberRemovalReport(report: ObjectRemovalReport): void {
  reports.set(report.jobId, report);
}

/** Fed by `startRemovalSync`: progress of the running job (other jobs are ignored). */
export function removalProgress(event: JobProgress_Deserialize): void {
  const { job } = useRemovalStore.getState();
  if (job?.id !== event.jobId) return;
  useRemovalStore.setState({ job: { ...job, progress: event.progress ?? null } });
}

/** Takes the tracked object `region` out of what `clip` shows. */
export async function removeObject(clip: ClipId, region: TrackedRegionId): Promise<void> {
  const { job, area } = useRemovalStore.getState();
  if (job) return;
  let id: JobId;
  try {
    id = await commands.startObjectRemoval({ clip, region, margin: AREAS[area] });
  } catch (error) {
    logError(error);
    const tr = t.inspector.removal;
    showToast(
      isIpcError(error) && error.kind === "unavailable"
        ? { tone: "error", text: tr.failed, detail: tr.unavailable }
        : errorToast(error, tr.failed),
    );
    return;
  }
  useRemovalStore.setState({ job: { id, clip, progress: null, cancelling: false } });
  void waitForJob(id).then(({ error }) => finishRemoval(id, error));
}

/** Cancels the running job; its `jobFinished` (`cancelled`) ends it without a toast. */
export function cancelRemoval(): void {
  const { job } = useRemovalStore.getState();
  if (!job || job.cancelling) return;
  useRemovalStore.setState({ job: { ...job, cancelling: true } });
  void run(commands.cancelJob(job.id));
}

/** What a finished run says, with a warning when much of the background had to be made up. */
export function removalToast(madeUp: number): ToastInput {
  const tr = t.inspector.removal;
  if (madeUp < MADE_UP_NOTICE) return { tone: "success", text: tr.done };
  return { tone: "info", text: tr.done, detail: tr.madeUp(Math.round(madeUp * 100)) };
}

/** The end of a job: its result, nothing after a cancel, else the failure. */
export function finishRemoval(id: JobId, error: IpcError | null): void {
  const tr = t.inspector.removal;
  const report = reports.get(id);
  reports.delete(id);
  if (useRemovalStore.getState().job?.id === id) useRemovalStore.setState({ job: null });
  if (error?.kind === "stale")
    showToast({ tone: "error", text: tr.failed, detail: t.inspector.framing.clipChanged });
  else if (error) {
    if (error.kind !== "cancelled") showToast(errorToast(error, tr.failed));
  } else if (report) showToast(removalToast(report.madeUp ?? 0));
}

/** Shows `clip` without the removed object, or with it again: no new run, one undo step. */
export function showRemoval(clip: ClipId, removal: ClipRemovalView_Serialize, shown: boolean): void {
  void run(commands.showObjectRemoval(clip, removal.id, shown));
}

/** Feeds the events of the job into this state. Start it once from `App`; returns the cleanup. */
export function startRemovalSync(): () => void {
  const subscriptions = [
    events.jobProgress.listen((e) => removalProgress(e.payload)),
    events.objectRemovalReport.listen((e) => rememberRemovalReport(e.payload)),
  ];
  for (const subscription of subscriptions) subscription.catch(useAppStore.getState().reportError);
  return () => {
    for (const subscription of subscriptions) {
      void subscription.then((stop) => stop()).catch(() => undefined);
    }
  };
}
