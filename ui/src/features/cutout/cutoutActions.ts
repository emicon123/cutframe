/**
 * What the user does with cutouts (F4.01, F4.02, task 0930; design `local-cutout.md` §7). Turning
 * one on is an edit; preparing it is a job that changes nothing in the project. A model is only
 * downloaded after a yes in `CutoutConsentDialog`; after a no the effect stays on and the whole
 * picture shows until "Prepare cutout".
 */
import {
  type ClipId,
  commands,
  type CutoutModel,
  type CutoutSubject_Deserialize,
  events,
  type IpcError,
  type JobId,
  type JobStage,
  type TrackedRegionId,
} from "@/bindings";
import { eyedropperStore } from "@/features/compositing/eyedropper";
import { type InspectorItem, inspectorItems } from "@/features/inspector/sections";
import type { Point } from "@/features/preview/manipulate";
import { useTrackingStore } from "@/features/tracking/objectTracking";
import { t } from "@/i18n";
import { errorToast, isIpcError, logError } from "@/ipc/errors";
import { waitForJob } from "@/ipc/jobResults";
import { run, useAppStore } from "@/stores/appStore";
import { playheadStore } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { selectionStore } from "@/stores/selectionStore";
import { showToast, type ToastInput } from "@/stores/toastStore";

import {
  applyCutoutStates,
  brushStillFits,
  canCutOut,
  CUTOUT_ID,
  type CutoutBrush,
  cutoutProgress,
  disarmBrush,
  MAX_CUTOUT_MARKS,
  removalOf,
  subjectOf,
  useCutoutStore,
} from "./cutoutStore";
import { strokePoints } from "./strokePoints";

/** The clips of the open timeline among `ids`, from the latest project state. */
function itemsOf(ids: readonly ClipId[]): InspectorItem[] {
  const project = useProjectStore.getState().state?.project;
  return project ? inspectorItems(project, ids) : [];
}

// ── Preparing ─────────────────────────────────────────────────────────────────────────────────

/** Why a job did not start or failed. */
export function cutoutFailureToast(error: unknown): ToastInput {
  const tc = t.inspector.cutout;
  const kind = isIpcError(error) ? error.kind : null;
  if (kind === "busy") return { tone: "info", text: tc.busy };
  if (kind === "unavailable") return { tone: "error", text: tc.failed, detail: tc.unavailable };
  return errorToast(error, tc.failed);
}

function follow(id: JobId, stage: JobStage, progress: number | null): void {
  useCutoutStore.setState({ job: { id, stage, progress, cancelling: false } });
  void waitForJob(id).then(({ error }) => finishCutout(id, error));
}

/** The end of the job: nothing after a cancel, else a toast. What is done stays in any case. */
export function finishCutout(id: JobId, error: IpcError | null): void {
  if (useCutoutStore.getState().job?.id !== id) return;
  useCutoutStore.setState({ job: null });
  if (!error) showToast({ tone: "success", text: t.inspector.cutout.done });
  else if (error.kind !== "cancelled") showToast(cutoutFailureToast(error));
}

/** The models the cutouts of `clips` need (empty: of the whole project). */
function modelsFor(clips: readonly ClipId[]): Set<CutoutModel> {
  const { states } = useCutoutStore.getState();
  const wanted =
    clips.length > 0 ? clips : [...states].flatMap(([id, s]) => (s.kind === "missing" ? [id] : []));
  const items = itemsOf(wanted);
  // Not known: a clip inside a compound clip is not in the open timeline, or no states came yet.
  if (items.length === 0 || items.length < wanted.length) return new Set(["people", "object"]);
  return new Set(items.map((item) => subjectOf(item.clip).kind));
}

/** A start is on its way: a second click does nothing. */
let starting = false;

async function start(clips: readonly ClipId[], allowDownload: boolean): Promise<void> {
  const id = await commands.startCutout([...clips], allowDownload);
  follow(id, allowDownload ? "downloadingModel" : "cuttingOut", null);
}

async function onlyOnce(work: () => Promise<void>): Promise<void> {
  if (starting) return;
  starting = true;
  try {
    await work();
  } catch (error) {
    logError(error);
    showToast(cutoutFailureToast(error));
  } finally {
    starting = false;
  }
}

/**
 * Prepares what is missing of `clips` (empty: of the whole project), after a question when a model
 * has to be downloaded. `subject` when it was changed just now and the project mirror may be behind.
 */
export async function prepareCutouts(clips: readonly ClipId[], subject?: CutoutModel): Promise<void> {
  if (useCutoutStore.getState().job) {
    showToast({ tone: "info", text: t.inspector.cutout.busy });
    return;
  }
  if (itemsOf(clips).some((item) => item.media && item.media.status !== "online")) {
    showToast({ tone: "error", text: t.inspector.cutout.failed, detail: t.inspector.cutout.offline });
    return;
  }
  await onlyOnce(async () => {
    const needed = subject ? new Set([subject]) : modelsFor(clips);
    const missing = (await commands.listCutoutModels()).filter((m) => !m.downloaded && needed.has(m.model));
    if (missing.length === 0) await start(clips, false);
    else {
      const bytes = missing.reduce((sum, model) => sum + Number(model.bytes), 0);
      useCutoutStore.setState({ consent: { clips: [...clips], bytes: String(bytes) } });
    }
  });
}

/** The answer in the download question. */
export async function answerCutoutConsent(yes: boolean): Promise<void> {
  const { consent } = useCutoutStore.getState();
  if (!consent) return;
  useCutoutStore.setState({ consent: null });
  if (yes) await onlyOnce(() => start(consent.clips, true));
}

/** Cancels the running job; what is finished stays and the next one goes on from there. */
export function cancelCutout(): void {
  const { job } = useCutoutStore.getState();
  if (!job || job.cancelling) return;
  useCutoutStore.setState({ job: { ...job, cancelling: true } });
  void run(commands.cancelJob(job.id)).then((done) => {
    // Refused (and reported): the button works again.
    const now = useCutoutStore.getState().job;
    if (done === undefined && now?.id === job.id)
      useCutoutStore.setState({ job: { ...now, cancelling: false } });
  });
}

// ── Edits ─────────────────────────────────────────────────────────────────────────────────────

const worked = (result: unknown) => result !== undefined;

/** The switch: a clip switched off keeps its settings. */
export async function setBackgroundRemoval(clips: readonly ClipId[], on: boolean): Promise<void> {
  const items = itemsOf(clips).filter(canCutOut);
  const refs = items.flatMap(({ clip }) => {
    const instance = removalOf(clip);
    return instance && instance.enabled !== on ? [{ clip: clip.id, effect: instance.id }] : [];
  });
  const without = on ? items.filter(({ clip }) => !removalOf(clip)).map(({ clip }) => clip.id) : [];
  if (refs.length > 0 && !worked(await run(commands.setEffectEnabled(refs, on)))) return;
  // First in the stack: the clip's other effects see the cut out picture.
  if (without.length > 0 && !worked(await run(commands.addEffect(without, CUTOUT_ID, null, 0)))) return;
  if (on && refs.length + without.length > 0) await prepareCutouts(items.map(({ clip }) => clip.id));
}

/** Changes what is cut out; prepared at once when an effect of the clip uses it. */
export async function setCutoutSubject(clip: ClipId, subject: CutoutSubject_Deserialize): Promise<void> {
  const used = useCutoutStore.getState().states.has(clip);
  if (!worked(await run(commands.setCutoutSubject(clip, subject, false)))) return;
  if (used) await prepareCutouts([clip], subject.kind);
}

/** "Cut out" on a tracked object: its clip shows only this object. */
export async function cutOutObject(clip: ClipId, region: TrackedRegionId): Promise<void> {
  const [item] = itemsOf([clip]);
  if (!item) return;
  const subject = subjectOf(item.clip);
  const instance = removalOf(item.clip);
  if (!instance || subject.kind !== "object" || subject.region !== region) {
    const edit = commands.setCutoutSubject(clip, { kind: "object", region }, true);
    if (!worked(await run(edit))) return;
  }
  // The command leaves a removal that is switched off as it is.
  if (instance && !instance.enabled) {
    const on = commands.setEffectEnabled([{ clip, effect: instance.id }], true);
    if (!worked(await run(on))) return;
  }
  await prepareCutouts([clip], "object");
}

/** After a package that reads a cutout went on `clips`: prepares those that can have one. */
export function prepareForEffect(clips: readonly ClipId[]): void {
  const able = itemsOf(clips).filter(canCutOut);
  if (able.length > 0) void prepareCutouts(able.map(({ clip }) => clip.id));
}

/** A finished stroke, painted on the frame at `at`: one undo step. The brush stays on. */
export async function paintCutout(clip: ClipId, at: number, stroke: readonly Point[]): Promise<void> {
  const { brush } = useCutoutStore.getState();
  const points = strokePoints(stroke);
  const [item] = itemsOf([clip]);
  if (!item || brush?.clip !== clip || points.length === 0) return;
  const tc = t.inspector.cutout;
  const subject = subjectOf(item.clip);
  const marks = subject.kind === "object" ? (subject.marks?.length ?? 0) : 0;
  if (marks + points.length > MAX_CUTOUT_MARKS) {
    showToast({ tone: "info", text: tc.tooManyMarks });
    return;
  }
  try {
    await commands.addCutoutMarks(clip, at, points, brush.keep);
  } catch (error) {
    logError(error);
    showToast(
      isIpcError(error) && error.kind === "invalidEdit"
        ? { tone: "info", text: tc.markRefused, detail: tc.markRefusedWhy }
        : errorToast(error, tc.markRefused),
    );
  }
}

export function clearCutoutMarks(clip: ClipId): void {
  void run(commands.clearCutoutMarks(clip));
}

// ── Sync ──────────────────────────────────────────────────────────────────────────────────────

/** A job that was running before a webview reload is followed again. */
async function adoptJob(): Promise<void> {
  const { jobs } = await commands.listJobs();
  const job = jobs.find((each) => each.kind === "cutout");
  if (job && !starting && !useCutoutStore.getState().job) follow(job.id, job.stage, job.progress ?? null);
}

/**
 * Mirrors Rust's cutout states and the job's progress, and turns the brush off when playback
 * starts, its clip is deselected or loses its object, or another draw mode is turned on. Start it
 * once from `App`; returns the cleanup.
 */
export function startCutoutSync(): () => void {
  let disposed = false;
  const { reportError } = useAppStore.getState();
  const subscriptions = [
    events.cutoutStatesChanged.listen((e) => applyCutoutStates(e.payload)),
    events.jobProgress.listen((e) => cutoutProgress(e.payload)),
  ];
  // Subscribed first, so no change is missed in between; the store drops the older states.
  void Promise.all(subscriptions)
    .then(async () => {
      if (disposed) return;
      applyCutoutStates(await commands.getCutoutStates());
      await adoptJob();
    })
    .catch(reportError);
  const whileArmed = (leave: (brush: CutoutBrush) => boolean) => () => {
    const { brush } = useCutoutStore.getState();
    if (brush && leave(brush)) disarmBrush();
  };
  const stops = [
    playheadStore.subscribe(
      whileArmed(() => {
        const s = playheadStore.getState();
        return (s.source?.state ?? s.state) === "playing";
      }),
    ),
    selectionStore.subscribe(whileArmed((brush) => !selectionStore.getState().clips.includes(brush.clip))),
    useProjectStore.subscribe(whileArmed((brush) => !brushStillFits(brush))),
    useTrackingStore.subscribe(whileArmed(() => useTrackingStore.getState().drawing !== null)),
    eyedropperStore.subscribe(whileArmed(() => eyedropperStore.getState().clips !== null)),
  ];
  return () => {
    disposed = true;
    for (const stop of stops) stop();
    for (const subscription of subscriptions) {
      void subscription.then((stop) => stop()).catch(() => undefined);
    }
  };
}
