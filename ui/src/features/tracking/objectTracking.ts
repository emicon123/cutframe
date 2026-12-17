/**
 * Track an object (F3.38, task 0766; design `region-tracking.md` §2, §7): the draw mode armed by
 * "Track object", the box being drawn, the running tracking job, the selected row of the tracked
 * objects list and the toasts at the end. UI state only: the stored regions arrive through
 * `project-changed` (`ProjectView.trackedRegions`); Rust adds one as one undo step (`trackObject`).
 */
import { create } from "zustand";

import {
  type ClipId,
  commands,
  events,
  type IpcError,
  type JobId,
  type JobProgress_Deserialize,
  type ObjectTrackingReport,
  type PreviewRegionTarget_Serialize,
  type RegionBox,
  type TrackedRegionId,
  type TrackView_Serialize,
} from "@/bindings";
import type { InspectorItem } from "@/features/inspector/sections";
import { t } from "@/i18n";
import { errorToast, isIpcError, logError } from "@/ipc/errors";
import { waitForJob } from "@/ipc/jobResults";
import { formatTenths } from "@/lib/time";
import { run, useAppStore } from "@/stores/appStore";
import { playheadStore } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { selectionStore } from "@/stores/selectionStore";
import { showToast, type ToastInput } from "@/stores/toastStore";

export type TrackingJob = {
  id: JobId;
  /** The tracked clip: only its inspector shows the progress. */
  clip: ClipId;
  /** 0..=1, `null` until the first `job-progress`. */
  progress: number | null;
  cancelling: boolean;
};

type TrackingState = {
  /** "Track object" is armed: the next drag on the preview draws the box on this clip. */
  drawing: { clip: ClipId } | null;
  /** The box being drawn (source UV), while dragging. */
  draft: RegionBox | null;
  job: TrackingJob | null;
  /** The selected row: its box is drawn on the paused preview while its clip is selected. */
  selected: { clip: ClipId; region: TrackedRegionId } | null;
};

export const useTrackingStore = create<TrackingState>()(() => ({
  drawing: null,
  draft: null,
  job: null,
  selected: null,
}));

// ── Availability ──────────────────────────────────────────────────────────────────────────────

/** A clip of a video file (not a photo, freeze frame, text or shape) that draws. */
export function canTrackObjects(item: InspectorItem): boolean {
  return item.clip.visual != null && item.clip.source.kind === "media" && item.media?.kind === "video";
}

/** Whether `time` (the playhead) is inside `clip`. */
export const playheadInside = (clip: { start: number; duration: number }, time: number): boolean =>
  time >= clip.start && time < clip.start + clip.duration;

/** Why "Track object" is disabled for `item`, or `null` when it can start. */
export function trackDisabledReason(
  item: InspectorItem,
  job: TrackingJob | null,
  playheadOver: boolean,
): string | null {
  const tt = t.inspector.tracking;
  if (job) return tt.running;
  if (item.track.locked) return t.errors.kinds.trackLocked;
  if (item.media?.status === "offline") return t.inspector.faceBlur.offline;
  if (!playheadOver) return tt.outside;
  return null;
}

// ── Draw mode ─────────────────────────────────────────────────────────────────────────────────

export function armTracking(clip: ClipId): void {
  if (useTrackingStore.getState().job) return;
  useTrackingStore.setState({ drawing: { clip }, draft: null });
}

export function disarmTracking(): void {
  const { drawing, draft } = useTrackingStore.getState();
  if (drawing !== null || draft !== null) useTrackingStore.setState({ drawing: null, draft: null });
}

/**
 * The armed clip and its source aspect (display width / height, 1 when unknown) for the preview
 * pointer, or `null` when the draw mode is off.
 */
export function drawingTarget(): { clip: ClipId; aspect: number } | null {
  const { drawing } = useTrackingStore.getState();
  if (!drawing) return null;
  const project = useProjectStore.getState().state?.project;
  const clip = project?.tracks.flatMap((track) => track.clips).find((c) => c.id === drawing.clip);
  const mediaId = clip?.source.kind === "media" ? clip.source.media : null;
  const media = project?.media.find((m) => m.id === mediaId);
  const width = media?.displayWidth ?? 0;
  const height = media?.displayHeight ?? 0;
  return { clip: drawing.clip, aspect: width > 0 && height > 0 ? width / height : 1 };
}

/** The box being drawn; `null` when the drag ends without one. */
export function setTrackingDraft(draft: RegionBox | null): void {
  useTrackingStore.setState({ draft });
}

export function selectTrackedRegion(selected: TrackingState["selected"]): void {
  useTrackingStore.setState({ selected });
}

// ── Overlay ───────────────────────────────────────────────────────────────────────────────────

/**
 * The tracking box of `setPreviewOverlay`: the armed clip with the box being drawn, or the
 * selected row's box while its clip is the only selected clip and still lists the region.
 */
export function regionTarget(
  state: Pick<TrackingState, "drawing" | "draft" | "selected">,
  tracks: readonly TrackView_Serialize[],
  selection: readonly ClipId[],
): PreviewRegionTarget_Serialize | null {
  if (state.drawing) return { clip: state.drawing.clip, draft: state.draft, tracked: null };
  const { selected } = state;
  if (!selected || !selection.includes(selected.clip)) return null;
  const clip = tracks.flatMap((track) => track.clips).find((c) => c.id === selected.clip);
  if (!clip?.trackedRegions.includes(selected.region)) return null;
  return { clip: selected.clip, draft: null, tracked: selected.region };
}

// ── Job ───────────────────────────────────────────────────────────────────────────────────────

/** `objectTrackingReport`s by job, kept until the job's `jobFinished` is handled. */
const reports = new Map<JobId, ObjectTrackingReport>();

/** Fed by `startObjectTrackingSync`: the report arrives just before the job's `jobFinished`. */
export function rememberTrackingReport(report: ObjectTrackingReport): void {
  reports.set(report.jobId, report);
}

/** Fed by `startObjectTrackingSync`: progress of the running job (other jobs are ignored). */
export function trackingProgress(event: JobProgress_Deserialize): void {
  const { job } = useTrackingStore.getState();
  if (job?.id !== event.jobId) return;
  useTrackingStore.setState({ job: { ...job, progress: event.progress ?? null } });
}

/** The text of an immediate `startObjectTracking` failure. */
export function trackingStartErrorText(error: unknown): string {
  const tt = t.inspector.tracking;
  if (!isIpcError(error)) return t.errors.unknown;
  if (error.kind === "busy") return tt.running;
  if (error.kind === "unavailable") return tt.unavailable;
  if (error.kind === "invalidEdit") return tt.invalid;
  return t.errors.kinds[error.kind];
}

/**
 * Starts tracking `box` (drawn on the frame at the playhead) through `clip` and follows the job to
 * its end. Leaves the draw mode. An immediate failure becomes a toast.
 */
export async function startTracking(clip: ClipId, box: RegionBox): Promise<void> {
  useTrackingStore.setState({ drawing: null, draft: null });
  if (useTrackingStore.getState().job) return;
  const at = playheadStore.getState().time;
  let id: JobId;
  try {
    id = await commands.startObjectTracking({ clip, at, center: box.center, size: box.size });
  } catch (error) {
    logError(error);
    showToast({ tone: "error", text: t.inspector.tracking.failed, detail: trackingStartErrorText(error) });
    return;
  }
  useTrackingStore.setState({ job: { id, clip, progress: null, cancelling: false } });
  void waitForJob(id).then(({ error }) => finishTracking(id, error));
}

/** Cancels the running job; its `jobFinished` (`cancelled`) ends it without a toast. */
export function cancelTracking(): void {
  const { job } = useTrackingStore.getState();
  if (!job || job.cancelling) return;
  useTrackingStore.setState({ job: { ...job, cancelling: true } });
  void run(commands.cancelJob(job.id));
}

/** The toast for a successful run: tracked (all or part of the clip), or why nothing was stored. */
export function trackingToast(report: ObjectTrackingReport | undefined): ToastInput {
  const tt = t.inspector.tracking;
  if (!report?.region) {
    const failure = report?.failure;
    return { tone: "info", text: failure ? tt.failures[failure] : tt.notTracked };
  }
  const { coveredStart, coveredEnd } = report;
  if (report.partial && coveredStart != null && coveredEnd != null) {
    return { tone: "success", text: tt.partial(formatTenths(coveredStart), formatTenths(coveredEnd)) };
  }
  return { tone: "success", text: tt.done };
}

/** The end of a job: the report's toast and the new row selected, nothing after a cancel. */
export function finishTracking(id: JobId, error: IpcError | null): void {
  const report = reports.get(id);
  reports.delete(id);
  if (useTrackingStore.getState().job?.id === id) useTrackingStore.setState({ job: null });
  if (error) {
    if (error.kind !== "cancelled") showToast(errorToast(error, t.inspector.tracking.failed));
    return;
  }
  if (report?.region) useTrackingStore.setState({ selected: { clip: report.clip, region: report.region } });
  showToast(trackingToast(report));
}

/**
 * Feeds the tracking events into this state (`jobProgress` of the running job, its
 * `objectTrackingReport` before `jobFinished`) and leaves the draw mode when playback starts or
 * the armed clip is no longer selected. Start it once from `App`; returns the cleanup.
 */
export function startObjectTrackingSync(): () => void {
  const subscriptions = [
    events.jobProgress.listen((e) => trackingProgress(e.payload)),
    events.objectTrackingReport.listen((e) => rememberTrackingReport(e.payload)),
  ];
  for (const subscription of subscriptions) {
    subscription.catch(useAppStore.getState().reportError);
  }
  const stopPlayhead = playheadStore.subscribe((s) => {
    if ((s.source?.state ?? s.state) === "playing") disarmTracking();
  });
  const stopSelection = selectionStore.subscribe((s) => {
    const { drawing } = useTrackingStore.getState();
    if (drawing && !s.clips.includes(drawing.clip)) disarmTracking();
  });
  return () => {
    stopPlayhead();
    stopSelection();
    for (const subscription of subscriptions) {
      void subscription.then((stop) => stop()).catch(() => undefined);
    }
  };
}
