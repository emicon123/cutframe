/**
 * One background job of the *Auto* tab at a time per slot: started, followed by `autoSync`,
 * cancelled and awaited the same way for highlights and the auto edit.
 */
import { commands, type IpcError, type JobId, type JobProgress_Deserialize } from "@/bindings";
import { t } from "@/i18n";
import { errorToast, isIpcError, logError } from "@/ipc/errors";
import { waitForJob } from "@/ipc/jobResults";
import { run } from "@/stores/appStore";
import { showToast } from "@/stores/toastStore";

export type AutoJob = {
  id: JobId;
  /** 0..=1, `null` until the first `job-progress`. */
  progress: number | null;
  cancelling: boolean;
};

/** Where a store keeps its running job. */
export type JobSlot = {
  get: () => AutoJob | null;
  set: (job: AutoJob | null) => void;
};

/** `stale`: the project changed since the analysis. Every other failure was shown already. */
export type AutoJobEnd = { id: JobId; ok: true } | { ok: false; stale: boolean };

/** Shows why something failed; `stale` is a state of the panel, not a toast. */
export function showAutoError(error: unknown, title: string): AutoJobEnd {
  if (isIpcError(error)) {
    if (error.kind === "stale") return { ok: false, stale: true };
    if (error.kind === "cancelled") return { ok: false, stale: false };
  }
  logError(error);
  // The general texts of these kinds speak of exports and of missing features.
  const reasons: Partial<Record<IpcError["kind"], string>> = t.auto.errors;
  const detail = isIpcError(error) ? reasons[error.kind] : undefined;
  showToast(detail ? { tone: "error", text: title, detail } : errorToast(error, title));
  return { ok: false, stale: false };
}

/** Starts a job in `slot` and waits for its end; failures are shown under `title`. */
export async function runAutoJob(
  slot: JobSlot,
  start: () => Promise<JobId>,
  title: string,
): Promise<AutoJobEnd> {
  let id: JobId;
  try {
    id = await start();
  } catch (error) {
    return showAutoError(error, title);
  }
  slot.set({ id, progress: null, cancelling: false });
  const { error } = await waitForJob(id);
  if (slot.get()?.id === id) slot.set(null);
  return error ? showAutoError(error, title) : { ok: true, id };
}

/** Fed by `autoSync`: progress of the job in `slot` (other jobs are ignored). */
export function autoJobProgress(slot: JobSlot, event: JobProgress_Deserialize): void {
  const job = slot.get();
  if (job?.id === event.jobId) slot.set({ ...job, progress: event.progress ?? null });
}

/** Cancels the job in `slot`; its `jobFinished` (`cancelled`) ends it without a toast. */
export function cancelAutoJob(slot: JobSlot): void {
  const job = slot.get();
  if (!job || job.cancelling) return;
  slot.set({ ...job, cancelling: true });
  void run(commands.cancelJob(job.id));
}
