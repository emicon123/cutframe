import { create } from "zustand";

import {
  commands,
  type ClipId,
  type ExportCapabilities,
  type ExportReport,
  type ExportSettings_Deserialize,
  type JobFinished,
  type JobId,
  type JobProgress,
  type JobStage,
  type LoudnessMeasurement,
  type MediaId,
} from "@/bindings";
import { clipLabel } from "@/features/timeline/renderer";
import { t } from "@/i18n";
import { run } from "@/stores/appStore";
import { showMainTimeline } from "@/stores/openTimeline";
import { useProjectStore } from "@/stores/projectStore";
import { showToast } from "@/stores/toastStore";

import { addSample, type ProgressSample } from "./eta";
import { type ExportEnd, exportEndToast } from "./outcome";

/** The running export as the progress card shows it (export.md §7). */
export type ExportJob = {
  id: JobId;
  /** `null` until the first `jobProgress`. */
  stage: JobStage | null;
  /** 0..=1 while encoding; `null` in the stages without a value. */
  progress: number | null;
  /** Encoding progress of the last 5 s, for the ETA. */
  samples: ProgressSample[];
  /** When the first encoding progress arrived (same clock as `samples`). */
  encodingSince: number | null;
  /** Cancel was asked; waiting for `jobFinished`. */
  cancelling: boolean;
};

/** A file a video or audio export wrote: the card's done state (task 0400). */
export type ExportedFile = {
  id: JobId;
  path: string;
  /** The loudness of the exported sound (audio-polish.md §6.3); `null` without sound. */
  loudness: LoudnessMeasurement | null;
};

export type ExportState = {
  dialogOpen: boolean;
  /** The session's encoder probe; `null` until the dialog first asked. */
  capabilities: ExportCapabilities | null;
  /** The running video or audio export (one at a time, export.md §5.1); `null` when none runs. */
  job: ExportJob | null;
  /**
   * Still-frame exports started and not finished. They run beside `job` (export.md §10.2), never
   * show the card and do not keep the app from quitting.
   */
  stills: JobId[];
  /** Still starts whose `startExport` has not resolved: export progress of an unknown job is theirs. */
  pendingStills: number;
  /** Reports whose `jobFinished` has not arrived yet; a still's can arrive while a video runs. */
  reports: ExportReport[];
  /** The last video or audio export that wrote a file, until dismissed or the next export starts. */
  done: ExportedFile | null;
  /** Recently finished ids, so a late `started` or progress does not bring a job back. */
  finished: JobId[];
};

export type ExportAction =
  | { type: "started"; id: JobId; still: boolean }
  | { type: "stillStarting" }
  | { type: "stillStartFailed" }
  | { type: "progress"; event: JobProgress; now: number }
  | { type: "report"; event: ExportReport }
  | { type: "finished"; id: JobId }
  | { type: "cancelRequested" }
  | { type: "dismissDone" }
  | { type: "capabilities"; capabilities: ExportCapabilities }
  | { type: "dialog"; open: boolean };

const EXPORT_STAGES: ReadonlySet<JobStage> = new Set<JobStage>([
  "exportPreparing",
  "exportEncoding",
  "exportFinalizing",
]);

const FINISHED_MEMORY = 8;

export const initialExportState: ExportState = {
  dialogOpen: false,
  capabilities: null,
  job: null,
  stills: [],
  pendingStills: 0,
  reports: [],
  done: null,
  finished: [],
};

const newJob = (id: JobId): ExportJob => ({
  id,
  stage: null,
  progress: null,
  samples: [],
  encodingSince: null,
  cancelling: false,
});

/**
 * Applies one event or user action, routing by job id. Events can arrive before `startExport`
 * resolves, and only one video or audio export runs at a time, so export progress of an unknown
 * job is the running export (this also picks up an export a reloaded webview did not start),
 * except beside a known export or while a still starts: then it is a still's.
 */
export function exportReducer(state: ExportState, action: ExportAction): ExportState {
  switch (action.type) {
    case "started": {
      const { id } = action;
      if (action.still) {
        const pendingStills = Math.max(0, state.pendingStills - 1);
        if (state.finished.includes(id) || state.stills.includes(id)) return { ...state, pendingStills };
        return {
          ...state,
          pendingStills,
          stills: [...state.stills, id],
          job: state.job?.id === id ? null : state.job,
        };
      }
      if (state.finished.includes(id) || state.job?.id === id) return state;
      return { ...state, job: newJob(id), done: null };
    }
    case "stillStarting":
      return { ...state, pendingStills: state.pendingStills + 1 };
    case "stillStartFailed":
      return { ...state, pendingStills: Math.max(0, state.pendingStills - 1) };
    case "progress": {
      const { jobId, stage, progress = null } = action.event;
      if (!EXPORT_STAGES.has(stage) || state.finished.includes(jobId) || state.stills.includes(jobId)) {
        return state;
      }
      const known = state.job?.id === jobId ? state.job : null;
      if (known === null && (state.job !== null || state.pendingStills > 0)) return state;
      const job = known ?? newJob(jobId);
      const encoding = stage === "exportEncoding" && progress !== null;
      return {
        ...state,
        done: known ? state.done : null,
        job: {
          ...job,
          stage,
          progress,
          samples: encoding ? addSample(job.samples, { at: action.now, progress }) : job.samples,
          encodingSince: encoding ? (job.encodingSince ?? action.now) : job.encodingSince,
        },
      };
    }
    case "report":
      return {
        ...state,
        reports: [...state.reports.filter((r) => r.jobId !== action.event.jobId), action.event].slice(
          -FINISHED_MEMORY,
        ),
      };
    case "finished": {
      const { id } = action;
      const report = state.reports.find((r) => r.jobId === id);
      const isJob = state.job?.id === id;
      if (!isJob && !state.stills.includes(id) && report === undefined) return state;
      const outcome = report?.outcome;
      return {
        ...state,
        job: isJob ? null : state.job,
        stills: state.stills.filter((s) => s !== id),
        reports: state.reports.filter((r) => r.jobId !== id),
        done:
          isJob && outcome?.kind === "done"
            ? { id, path: outcome.path, loudness: outcome.loudness ?? null }
            : state.done,
        finished: [...state.finished, id].slice(-FINISHED_MEMORY),
      };
    }
    case "cancelRequested":
      return state.job ? { ...state, job: { ...state.job, cancelling: true } } : state;
    case "dismissDone":
      return { ...state, done: null };
    case "capabilities":
      // The probe result never goes back to "not probed" (a late first answer after the event).
      if (state.capabilities?.probed && !action.capabilities.probed) return state;
      return { ...state, capabilities: action.capabilities };
    case "dialog":
      return { ...state, dialogOpen: action.open };
  }
}

/**
 * How the export with this `jobFinished` ended, or `null` when it is not an export (any other
 * job). A cancelled export has no report; a failure without one is worded from the `IpcError`.
 */
export function exportEnd(state: ExportState, event: JobFinished): ExportEnd | null {
  const report = state.reports.find((r) => r.jobId === event.jobId) ?? null;
  if (state.job?.id !== event.jobId && !state.stills.includes(event.jobId) && report === null) return null;
  if (report) return { kind: "report", outcome: report.outcome };
  const error = event.result.Err;
  if (!error || error.kind === "cancelled") return { kind: "cancelled" };
  return { kind: "error", error };
}

type ExportStore = ExportState & { dispatch: (action: ExportAction) => void };

export const useExportStore = create<ExportStore>()((set) => ({
  ...initialExportState,
  dispatch: (action) => set((state) => exportReducer(state, action)),
}));

const dispatch = (action: ExportAction) => useExportStore.getState().dispatch(action);

/** The file name of a media id of the open project, for issue and failure texts. */
export function mediaName(id: MediaId): string {
  const media = useProjectStore.getState().state?.project.media.find((m) => m.id === id);
  return media?.fileName ?? t.export.unknownMedia;
}

/** The name of a clip of the open timeline; `null` for one inside a compound clip that is not open. */
export function clipName(id: ClipId): string | null {
  const tracks = useProjectStore.getState().state?.project.tracks ?? [];
  const clip = tracks.flatMap((track) => track.clips).find((c) => c.id === id);
  return clip ? clipLabel(clip) : null;
}

/**
 * Ends the export of `event` (if it is one): a video or audio export's card goes away or shows its
 * file, and the toast says how it ended, for a still too.
 */
export function finishExport(event: JobFinished): void {
  const end = exportEnd(useExportStore.getState(), event);
  if (end === null) return;
  dispatch({ type: "finished", id: event.jobId });
  if (end.kind === "report" && end.outcome.kind === "failed") {
    // English diagnostics for developers; the toast says it in words (ADR-0003 §5).
    console.error(`[export] ${end.outcome.error}: ${end.outcome.detail}`);
  }
  const toast = exportEndToast(end, mediaName);
  if (toast) showToast(toast);
}

/**
 * Opens the export dialog, the only way to it. An open compound clip is left first: an export is
 * the whole project, so the range, cover and still times must be times of the main timeline.
 */
export async function openExportDialog(): Promise<void> {
  if (await showMainTimeline()) dispatch({ type: "dialog", open: true });
}

export function closeExportDialog(): void {
  dispatch({ type: "dialog", open: false });
}

/**
 * Starts an export and records its job: a video or audio export becomes the card's job, a still
 * is only routed by id. Rejects with `startExport`'s error.
 */
export async function startExportJob(
  settings: ExportSettings_Deserialize,
  overwrite: boolean,
): Promise<JobId> {
  const still = settings.target.kind === "still";
  if (still) dispatch({ type: "stillStarting" });
  try {
    const id = await commands.startExport(settings, overwrite);
    dispatch({ type: "started", id, still });
    return id;
  } catch (error) {
    if (still) dispatch({ type: "stillStartFailed" });
    throw error;
  }
}

/** The done card's dismiss button. */
export function dismissExportDone(): void {
  dispatch({ type: "dismissDone" });
}

export function setCapabilities(capabilities: ExportCapabilities): void {
  dispatch({ type: "capabilities", capabilities });
}

/** A video or audio export runs (the quit guard); a still never counts. */
export function exportRunning(): boolean {
  return useExportStore.getState().job !== null;
}

/** The progress card's Cancel: asks Rust to stop; the card stays until `jobFinished`. */
export async function cancelExport(): Promise<void> {
  const job = useExportStore.getState().job;
  if (!job || job.cancelling) return;
  dispatch({ type: "cancelRequested" });
  await run(commands.cancelJob(job.id));
}

/** How long quitting waits for a cancelled export to clean up (export.md §5.1). */
export const QUIT_WAIT_MS = 2000;

/**
 * Cancels the running export and resolves once its `jobFinished` arrived, or after `timeoutMs`
 * (then `confirmClose` cancels it again). Resolves at once when no export runs.
 */
export async function stopExport(timeoutMs = QUIT_WAIT_MS): Promise<void> {
  if (!exportRunning()) return;
  const ended = new Promise<void>((resolve) => {
    const timer = setTimeout(done, timeoutMs);
    const unsubscribe = useExportStore.subscribe((s) => {
      if (s.job === null) done();
    });
    function done() {
      clearTimeout(timer);
      unsubscribe();
      resolve();
    }
  });
  await cancelExport();
  if (exportRunning()) await ended;
}
