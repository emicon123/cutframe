/**
 * Blur faces (F3.39, task 0765; design `face-tracking.md` §2, §6): the running face analysis, the
 * Blur / Mosaic and strength choice (remembered for the session, not a preference), the start and
 * cancel actions and the toasts at the end. The blurs themselves are ordinary `privacy-blur`
 * instances that arrive through `project-changed`; Rust adds them as one undo step (`blurFaces`).
 */
import { create } from "zustand";

import {
  type ClipId,
  commands,
  type EffectInfo_Serialize,
  events,
  type FaceBlurMode,
  type FaceBlurReport,
  type FacesFoundReport,
  type IpcError,
  type JobId,
  type JobProgress_Deserialize,
} from "@/bindings";
import type { InspectorItem } from "@/features/inspector/sections";
import { t } from "@/i18n";
import { errorToast, isIpcError, logError } from "@/ipc/errors";
import { waitForJob } from "@/ipc/jobResults";
import { run, useAppStore } from "@/stores/appStore";
import { showToast, type ToastInput } from "@/stores/toastStore";

export type FaceBlurJob = {
  id: JobId;
  /** Blurring every face, or only finding them to choose from (task 0775). */
  action: "blur" | "find";
  /** The analysed clip: only its inspector shows the progress. */
  clip: ClipId;
  /** 0..=1, `null` until the first `job-progress`. */
  progress: number | null;
  cancelling: boolean;
};

type FaceBlurState = {
  job: FaceBlurJob | null;
  mode: FaceBlurMode;
  /** `privacy-blur` strength; `null` keeps the package default. */
  strength: number | null;
};

export const useFaceBlurStore = create<FaceBlurState>()(() => ({ job: null, mode: "blur", strength: null }));

export function setFaceBlurMode(mode: FaceBlurMode): void {
  useFaceBlurStore.setState({ mode });
}

export function setFaceBlurStrength(strength: number): void {
  useFaceBlurStore.setState({ strength });
}

// ── Strength range ────────────────────────────────────────────────────────────────────────────

export const PRIVACY_BLUR = "privacy-blur";

export type StrengthRange = { min: number; max: number; step: number; default: number };

/** The manifest's range when the catalog is not loaded (`effects/privacy-blur/effect.json`). */
const FALLBACK_RANGE: StrengthRange = { min: 0.005, max: 0.15, step: 0.001, default: 0.04 };

/** The `privacy-blur` `strength` range from the effect catalog, so the slider matches the row's. */
export function strengthRange(effects: readonly EffectInfo_Serialize[] | null): StrengthRange {
  const param = effects
    ?.find((effect) => effect.id === PRIVACY_BLUR)
    ?.params.find((p) => p.id === "strength");
  if (param?.spec.type !== "float" || typeof param.default !== "number") return FALLBACK_RANGE;
  return {
    min: param.spec.min ?? FALLBACK_RANGE.min,
    max: param.spec.max ?? FALLBACK_RANGE.max,
    step: param.spec.step ?? FALLBACK_RANGE.step,
    default: param.default,
  };
}

// ── Availability ──────────────────────────────────────────────────────────────────────────────

/** A clip that shows a picture from a video or image file (or a freeze frame of one). */
export function canBlurFaces(item: InspectorItem): boolean {
  return item.clip.visual != null && item.media != null && item.media.kind !== "audio";
}

/** Why the Blur faces button is disabled for `item`, or `null` when it can start. */
export function disabledReason(item: InspectorItem, job: FaceBlurJob | null): string | null {
  const tf = t.inspector.faceBlur;
  if (job) return tf.running;
  if (item.track.locked) return t.errors.kinds.trackLocked;
  if (item.media?.status === "offline") return tf.offline;
  return null;
}

// ── Job ───────────────────────────────────────────────────────────────────────────────────────

/** `faceBlurReport`s by job, kept until the job's `jobFinished` is handled. */
const reports = new Map<JobId, FaceBlurReport>();
/** `facesFoundReport`s by job, likewise. */
const found = new Map<JobId, FacesFoundReport>();

/** Fed by `startFaceBlurSync`: the report arrives just before the job's `jobFinished`. */
export function rememberFaceBlurReport(report: FaceBlurReport): void {
  reports.set(report.jobId, report);
}

export function rememberFacesFound(report: FacesFoundReport): void {
  found.set(report.jobId, report);
}

/** Fed by `startFaceBlurSync`: progress of the running analysis (other jobs are ignored). */
export function faceBlurProgress(event: JobProgress_Deserialize): void {
  const { job } = useFaceBlurStore.getState();
  if (job?.id !== event.jobId) return;
  useFaceBlurStore.setState({ job: { ...job, progress: event.progress ?? null } });
}

/** The text of an immediate `startFaceBlur` failure. */
export function startErrorText(error: unknown): string {
  const tf = t.inspector.faceBlur;
  if (!isIpcError(error)) return t.errors.unknown;
  if (error.kind === "busy") return tf.running;
  if (error.kind === "unavailable") return tf.unavailable;
  if (error.kind === "invalidEdit") return tf.invalid;
  return t.errors.kinds[error.kind];
}

/**
 * Starts the analysis of `clip` with the remembered mode and strength and follows it to its end.
 * An untouched slider sends `defaultStrength` (the command takes a number, never `null`).
 * An immediate failure (`busy`, `invalidEdit`, `trackLocked`, `unavailable`) becomes a toast.
 */
export async function startFaceBlur(clip: ClipId, defaultStrength: number): Promise<void> {
  const { mode, strength } = useFaceBlurStore.getState();
  await startJob(clip, "blur", () =>
    commands.startFaceBlur({ clip, mode, strength: strength ?? defaultStrength }),
  );
}

/** Finds the faces of `clip` for the user to choose from (task 0775); blurs nothing. */
export async function startFindFaces(clip: ClipId): Promise<void> {
  await startJob(clip, "find", () => commands.startFindFaces(clip));
}

const failedText = (action: FaceBlurJob["action"]) =>
  action === "find" ? t.inspector.faceBlur.findFailed : t.inspector.faceBlur.failed;

async function startJob(
  clip: ClipId,
  action: FaceBlurJob["action"],
  start: () => Promise<JobId>,
): Promise<void> {
  if (useFaceBlurStore.getState().job) return;
  let id: JobId;
  try {
    id = await start();
  } catch (error) {
    logError(error);
    showToast({ tone: "error", text: failedText(action), detail: startErrorText(error) });
    return;
  }
  useFaceBlurStore.setState({ job: { id, action, clip, progress: null, cancelling: false } });
  void waitForJob(id).then(({ error }) => finishFaceBlur(id, error));
}

/** Cancels the running analysis; its `jobFinished` (`cancelled`) ends it without a toast. */
export function cancelFaceBlur(): void {
  const { job } = useFaceBlurStore.getState();
  if (!job || job.cancelling) return;
  useFaceBlurStore.setState({ job: { ...job, cancelling: true } });
  void run(commands.cancelJob(job.id));
}

/** The toast for a successful run: how many faces were blurred, or that none was found. */
export function reportToast(report: FaceBlurReport | undefined): ToastInput {
  const tf = t.inspector.faceBlur;
  const blurred = report?.effects.length ?? 0;
  if (!report || blurred === 0) return { tone: "info", text: tf.noFaces };
  return {
    tone: "success",
    text: tf.blurred(blurred),
    detail: report.skipped > 0 ? tf.skipped(report.skipped) : undefined,
  };
}

/** The toast after "Find faces": how many there are, and what to watch out for when choosing. */
export function foundToast(report: FacesFoundReport | undefined): ToastInput {
  const tf = t.inspector.faceBlur;
  const faces = report?.faces.length ?? 0;
  if (!report || faces === 0) return { tone: "info", text: tf.noFaces };
  const notes = [
    report.meetings > 0 ? tf.meetings : null,
    report.skipped > 0 ? tf.leftOut(report.skipped) : null,
  ].filter((note) => note !== null);
  return { tone: "success", text: tf.found(faces), detail: notes.join(" ") || undefined };
}

/** The end of an analysis: the report's toast, nothing after a cancel, else the failure. */
export function finishFaceBlur(id: JobId, error: IpcError | null): void {
  const report = reports.get(id);
  const faces = found.get(id);
  reports.delete(id);
  found.delete(id);
  const { job } = useFaceBlurStore.getState();
  const action = job?.id === id ? job.action : faces ? "find" : "blur";
  if (job?.id === id) useFaceBlurStore.setState({ job: null });
  if (error) {
    if (error.kind !== "cancelled") showToast(errorToast(error, failedText(action)));
    return;
  }
  showToast(action === "find" ? foundToast(faces) : reportToast(report));
}

/**
 * Feeds the face blur events into this state: `jobProgress` of the running analysis and its
 * `faceBlurReport` (before `jobFinished`, which `jobResults` delivers to `startFaceBlur`). Start it
 * before an analysis can start. Returns a cleanup function.
 */
export function startFaceBlurSync(): () => void {
  const subscriptions = [
    events.jobProgress.listen((e) => faceBlurProgress(e.payload)),
    events.faceBlurReport.listen((e) => rememberFaceBlurReport(e.payload)),
    events.facesFoundReport.listen((e) => rememberFacesFound(e.payload)),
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
