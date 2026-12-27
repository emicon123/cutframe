/**
 * Sync by audio (F3.58; design `audio-sync.md` §2, §6): moves the selected clips to where their
 * sound matches a clip that stays. The job shows in the job list; its result is a toast and one undo
 * step in Rust.
 */
import {
  type AudioSyncReport,
  type ClipId,
  type ClipView_Serialize,
  commands,
  events,
  type IpcError,
  type JobId,
  type ProjectView_Serialize,
  type TrackView_Serialize,
} from "@/bindings";
import { t } from "@/i18n";
import { errorToast, logError } from "@/ipc/errors";
import { waitForJob } from "@/ipc/jobResults";
import { FLICKS_PER_SECOND } from "@/lib/time";
import { useAppStore } from "@/stores/appStore";
import { showToast, type ToastInput } from "@/stores/toastStore";

/** From here on the toast names the drift: about a frame at 30 fps, where lips start to look wrong. */
const DRIFT_MS = 30;

type SyncTrack = Pick<TrackView_Serialize, "id" | "locked"> & {
  clips: readonly Pick<ClipView_Serialize, "id" | "link" | "audio">[];
};

/**
 * Whether `selected` has clips to sync: two with sound that are not linked to each other, at least
 * one of them off the main track and unlocked (Rust decides which ones move).
 */
export function canSyncAudio(
  project: Pick<ProjectView_Serialize, "mainTrack"> & { tracks: readonly SyncTrack[] },
  selected: readonly ClipId[],
): boolean {
  if (selected.length < 2) return false;
  const wanted = new Set(selected);
  const all = project.tracks.flatMap((track) => track.clips.map((clip) => ({ clip, track })));
  const stays = new Map<string, boolean>();
  for (const { clip } of all) {
    if (!wanted.has(clip.id)) continue;
    const unit = all.filter((o) => o.clip.id === clip.id || (clip.link != null && o.clip.link === clip.link));
    if (unit.every((o) => o.clip.audio == null)) continue;
    stays.set(
      clip.link ?? clip.id,
      unit.some((o) => o.track.locked || o.track.id === project.mainTrack),
    );
  }
  return stays.size >= 2 && [...stays.values()].includes(false);
}

/** Reports by job, kept until the job's `jobFinished` is handled. */
const reports = new Map<JobId, AudioSyncReport>();

export function rememberSyncReport(report: AudioSyncReport): void {
  reports.set(report.jobId, report);
}

/** Collects the reports; start it before a job can start. Returns a cleanup function. */
export function listenToAudioSync(): () => void {
  const subscription = events.audioSyncReport.listen((e) => rememberSyncReport(e.payload));
  subscription.catch(useAppStore.getState().reportError);
  return () => void subscription.then((stop) => stop()).catch(() => undefined);
}

export function syncToast(report: AudioSyncReport): ToastInput {
  const ts = t.edit.audioSync;
  if (report.synced.length === 0) return { tone: "info", text: ts.none, detail: ts.noneHint };
  const drift = Math.round((report.drift / FLICKS_PER_SECOND) * 1000);
  const details = [
    report.unmatched.length > 0 && ts.unmatched(report.unmatched.length),
    drift >= DRIFT_MS && ts.drift(drift),
    report.trimmed > 0 && ts.trimmed,
  ].filter((detail) => detail !== false);
  return {
    tone: report.unmatched.length > 0 || drift >= DRIFT_MS ? "info" : "success",
    text: ts.synced(report.synced.length),
    detail: details.length > 0 ? details.join(" ") : undefined,
  };
}

/** Syncs `clips`; an immediate failure becomes a toast. */
export async function syncByAudio(clips: readonly ClipId[]): Promise<void> {
  let id: JobId;
  try {
    id = await commands.startAudioSync([...clips]);
  } catch (error) {
    logError(error);
    showToast(errorToast(error, t.edit.audioSync.failed));
    return;
  }
  void waitForJob(id).then(({ error }) => finishSync(id, error));
}

/** The end of a job: its result, nothing after a cancel, else the failure. */
export function finishSync(id: JobId, error: IpcError | null): void {
  const ts = t.edit.audioSync;
  const report = reports.get(id);
  reports.delete(id);
  if (error?.kind === "stale") showToast({ tone: "error", text: ts.failed, detail: ts.clipChanged });
  else if (error) {
    if (error.kind !== "cancelled") showToast(errorToast(error, ts.failed));
  } else if (report) showToast(syncToast(report));
}
