/**
 * Collecting the project with all its files into one folder (F3.60, design `versions-archive.md`
 * §4). The job runs in the background; its progress and Cancel are in the background tasks menu.
 */
import { type ArchiveReport, commands, events, type IpcError, type JobId } from "@/bindings";
import { t } from "@/i18n";
import { errorToast, isIpcError, logError } from "@/ipc/errors";
import { waitForJob } from "@/ipc/jobResults";
import { openDialog } from "@/lib/dialogs";
import { useAppStore } from "@/stores/appStore";
import { showToast, type ToastInput } from "@/stores/toastStore";

/** `archiveReport`s by job, kept until the job's `jobFinished` is handled. */
const reports = new Map<JobId, ArchiveReport>();

export function rememberArchiveReport(report: ArchiveReport): void {
  reports.set(report.jobId, report);
}

/** Feeds the reports in. Start it before a job can start. Returns a cleanup function. */
export function startArchiveSync(): () => void {
  const subscription = events.archiveReport.listen((e) => rememberArchiveReport(e.payload));
  subscription.catch(useAppStore.getState().reportError);
  return () => void subscription.then((stop) => stop()).catch(() => undefined);
}

/** How many names of missing files fit in a toast. */
const NAMED = 3;

/** What to say when the job ends; nothing after a cancel. */
export function archiveToast(report: ArchiveReport | undefined, error: IpcError | null): ToastInput | null {
  if (error) return error.kind === "cancelled" ? null : errorToast(error, t.archive.failed);
  if (!report) return null;
  const action = { kind: "exportedFile", path: report.path, revealOnly: true } as const;
  const { missing } = report;
  if (missing.length === 0) return { tone: "success", text: t.archive.done, action };
  const names = missing.slice(0, NAMED).join(", ");
  return {
    tone: "error",
    text: t.archive.incomplete(missing.length),
    detail: missing.length > NAMED ? `${names}…` : names,
    action,
  };
}

/** File → Collect project files…: asks for a folder and starts the job. */
export async function collectProject(): Promise<void> {
  let id: JobId;
  try {
    const folder = await openDialog({ directory: true, multiple: false, title: t.archive.folderTitle });
    if (folder === null) return;
    id = await commands.startArchive(folder);
  } catch (error) {
    logError(error);
    if (isIpcError(error) && error.kind === "busy") showToast({ tone: "info", text: t.archive.busy });
    else showToast(errorToast(error, t.archive.failed));
    return;
  }
  showToast({ tone: "info", text: t.archive.started });
  const { error } = await waitForJob(id);
  const toast = archiveToast(reports.get(id), error);
  reports.delete(id);
  if (toast) showToast(toast);
}
