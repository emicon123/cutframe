/**
 * Framing (F3.34, F3.40, F3.41; design `motion-analysis.md` §9): the running scene detection,
 * stabilisation and auto reframe (at most one of each), their results as toasts, and the level of a
 * clip whose motion is measured already. Every result is one undo step in Rust.
 */
import { create } from "zustand";

import {
  type AutoReframeReport,
  type ClipId,
  commands,
  type IpcError,
  type JobId,
  type JobProgress_Deserialize,
  type SceneDetectionReport,
  type StabilizationReport,
  type StabilizeLevel,
  type TrackedRegionId,
} from "@/bindings";
import type { InspectorItem } from "@/features/inspector/sections";
import { t } from "@/i18n";
import { errorToast, logError } from "@/ipc/errors";
import { waitForJob } from "@/ipc/jobResults";
import { run } from "@/stores/appStore";
import { showToast, type ToastInput } from "@/stores/toastStore";

export type FramingKind = "sceneCuts" | "stabilize" | "reframe";

export type FramingJob = {
  id: JobId;
  clips: readonly ClipId[];
  /** 0..=1, `null` until the first `job-progress`. */
  progress: number | null;
  cancelling: boolean;
};

type FramingState = Record<FramingKind, FramingJob | null>;

const KINDS: readonly FramingKind[] = ["sceneCuts", "stabilize", "reframe"];
export const LEVELS: readonly StabilizeLevel[] = ["light", "medium", "strong"];

export const useFramingStore = create<FramingState>()(() => ({
  sceneCuts: null,
  stabilize: null,
  reframe: null,
}));

// ── What applies to a clip (pure) ─────────────────────────────────────────────────────────────

/** A clip of a video file that draws: not a photo, freeze frame, loop, compound or title. */
export const canAnalyse = (item: InspectorItem): boolean =>
  item.clip.visual != null &&
  item.clip.source.kind === "media" &&
  item.clip.source.loopLen == null &&
  item.media?.kind === "video";

/** Clips with the Framing section: also those that only kept a stabilisation (a freeze frame). */
export const hasFraming = (item: InspectorItem): boolean =>
  canAnalyse(item) || item.clip.visual?.stabilize != null;

/** Why `kind` cannot start for `items`, or `null` when it can. */
export function framingDisabledReason(
  items: readonly InspectorItem[],
  job: FramingJob | null,
): string | null {
  if (job) return t.inspector.framing.running;
  if (items.some((item) => item.track.locked)) return t.errors.kinds.trackLocked;
  if (items.some((item) => item.media?.status === "offline")) return t.inspector.faceBlur.offline;
  return null;
}

// ── Results ───────────────────────────────────────────────────────────────────────────────────

/** What a job reports just before its `jobFinished`. */
type Report =
  | { kind: "sceneCuts"; report: SceneDetectionReport }
  | { kind: "stabilize"; report: StabilizationReport }
  | { kind: "reframe"; report: AutoReframeReport };

/** Reports by job, kept until the job's `jobFinished` is handled. */
const reports = new Map<JobId, Report>();

/** Fed by `framingSync`. */
export function rememberFramingReport(report: Report): void {
  reports.set(report.report.jobId, report);
}

/** Fed by `framingSync`: progress of the running jobs (others are ignored). */
export function framingProgress(event: JobProgress_Deserialize): void {
  const state = useFramingStore.getState();
  for (const kind of KINDS) {
    const job = state[kind];
    if (job?.id === event.jobId)
      useFramingStore.setState({ [kind]: { ...job, progress: event.progress ?? null } });
  }
}

/** By how many percent the picture is enlarged at `zoom`. */
export const zoomPercent = (zoom: number | null | undefined): number =>
  Math.max(0, Math.ceil(((zoom ?? 1) - 1) * 100 - 0.05));

export function framingToast(result: Report): ToastInput {
  const tf = t.inspector.framing;
  switch (result.kind) {
    case "sceneCuts": {
      const { cuts } = result.report;
      return cuts === 0
        ? { tone: "info", text: tf.scenes.none }
        : { tone: "success", text: tf.scenes.found(cuts) };
    }
    case "stabilize": {
      const percent = zoomPercent(result.report.zoom);
      return percent === 0
        ? { tone: "info", text: tf.stabilize.steady }
        : { tone: "success", text: tf.stabilize.done, detail: tf.stabilize.enlarged(percent) };
    }
    case "reframe": {
      const { reframed, withoutSubject } = result.report;
      if (reframed.length === 0)
        return { tone: "info", text: tf.reframe.unchanged, detail: tf.reframe.unchangedHint };
      if (withoutSubject.length === 0) return { tone: "success", text: tf.reframe.done(reframed.length) };
      return {
        tone: "info",
        text: tf.reframe.done(reframed.length),
        detail: tf.reframe.centred(withoutSubject.length),
      };
    }
  }
}

const failedText = (kind: FramingKind): string => {
  const tf = t.inspector.framing;
  return { sceneCuts: tf.scenes.failed, stabilize: tf.stabilize.failed, reframe: tf.reframe.failed }[kind];
};

// ── Jobs ──────────────────────────────────────────────────────────────────────────────────────

async function start(kind: FramingKind, clips: readonly ClipId[], command: () => Promise<JobId>) {
  if (clips.length === 0 || useFramingStore.getState()[kind]) return;
  let id: JobId;
  try {
    id = await command();
  } catch (error) {
    logError(error);
    showToast(errorToast(error, failedText(kind)));
    return;
  }
  useFramingStore.setState({ [kind]: { id, clips, progress: null, cancelling: false } });
  void waitForJob(id).then(({ error }) => finishFraming(kind, id, error));
}

/** The end of a job: its result, nothing after a cancel, else the failure. */
export function finishFraming(kind: FramingKind, id: JobId, error: IpcError | null): void {
  const report = reports.get(id);
  reports.delete(id);
  if (useFramingStore.getState()[kind]?.id === id) useFramingStore.setState({ [kind]: null });
  if (error?.kind === "stale")
    showToast({ tone: "error", text: failedText(kind), detail: t.inspector.framing.clipChanged });
  else if (error) {
    if (error.kind !== "cancelled") showToast(errorToast(error, failedText(kind)));
  } else if (report) showToast(framingToast(report));
}

/** Cancels the running job of `kind`; its `jobFinished` (`cancelled`) ends it without a toast. */
export function cancelFraming(kind: FramingKind): void {
  const job = useFramingStore.getState()[kind];
  if (!job || job.cancelling) return;
  useFramingStore.setState({ [kind]: { ...job, cancelling: true } });
  void run(commands.cancelJob(job.id));
}

/** Splits `clip` wherever its video cuts to another scene. */
export const splitAtScenes = (clip: ClipId): Promise<void> =>
  start("sceneCuts", [clip], () => commands.startSceneDetection(clip));

/** Fills the canvas with `clips` and keeps their main face, or the tracked `region`, in view. */
export const autoReframe = (clips: readonly ClipId[], region: TrackedRegionId | null): Promise<void> =>
  start("reframe", clips, () => commands.startAutoReframe({ clips: [...clips], region }));

/**
 * Stabilises a clip at `level`, or turns it off with `null`: at once when its motion is measured
 * (`motionCovered`), else after an analysis.
 */
export async function stabilize(
  clip: Pick<InspectorItem["clip"], "id" | "motionCovered">,
  level: StabilizeLevel | null,
): Promise<void> {
  if (level === null || clip.motionCovered) await run(commands.setStabilization(clip.id, level));
  else await start("stabilize", [clip.id], () => commands.startStabilization(clip.id, level));
}
