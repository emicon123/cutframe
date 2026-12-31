/**
 * What the user does with the retouch effects (F4.07, F4.08, task 1040; design `face-retouch.md`
 * §6). Turning one on is an edit; finding the faces is a job that changes nothing in the project.
 * Until it is done, or after a cancel, the picture shows without the retouching.
 */
import { type ClipId, commands, events, type IpcError, type JobId } from "@/bindings";
import { instanceOf } from "@/features/compositing/mask";
import { canCutOut } from "@/features/cutout/cutoutStore";
import { type InspectorItem, inspectorItems } from "@/features/inspector/sections";
import { t } from "@/i18n";
import { errorToast, isIpcError, logError } from "@/ipc/errors";
import { waitForJob } from "@/ipc/jobResults";
import { run, useAppStore } from "@/stores/appStore";
import { playheadStore } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { showToast, type ToastInput } from "@/stores/toastStore";

import {
  applyFaceStates,
  BODY_ID,
  faceProgress,
  MAKEUP_ID,
  MAKEUP_PRESETS,
  type MakeupPreset,
  type RetouchEffect,
  useFaceStore,
} from "./retouchStore";

/** The clips of the open timeline among `ids` that can be retouched, from the latest project state. */
function itemsOf(ids: readonly ClipId[]): InspectorItem[] {
  const project = useProjectStore.getState().state?.project;
  return project ? inspectorItems(project, ids).filter(canCutOut) : [];
}

// ── Finding faces ─────────────────────────────────────────────────────────────────────────────

function failureToast(error: unknown): ToastInput {
  const tr = t.inspector.retouch;
  const kind = isIpcError(error) ? error.kind : null;
  if (kind === "busy") return { tone: "info", text: tr.busy };
  if (kind === "unavailable") return { tone: "error", text: tr.failed, detail: tr.unavailable };
  return errorToast(error, tr.failed);
}

function follow(id: JobId, progress: number | null): void {
  useFaceStore.setState({ job: { id, progress, cancelling: false } });
  void waitForJob(id).then(({ error }) => finishFaces(id, error));
}

/** The end of the job: nothing after a cancel, else a toast. What is done stays in any case. */
function finishFaces(id: JobId, error: IpcError | null): void {
  if (useFaceStore.getState().job?.id !== id) return;
  useFaceStore.setState({ job: null });
  if (!error) showToast({ tone: "success", text: t.inspector.retouch.done });
  else if (error.kind !== "cancelled") showToast(failureToast(error));
}

/** A start is on its way: a second click does nothing. */
let starting = false;

/** Finds the faces that are missing for the effects of `clips` (empty: of the whole project). */
export async function findFaces(clips: readonly ClipId[]): Promise<void> {
  if (starting) return;
  if (useFaceStore.getState().job) {
    showToast({ tone: "info", text: t.inspector.retouch.busy });
    return;
  }
  starting = true;
  try {
    follow(await commands.startFaceAnalysis([...clips]), null);
  } catch (error) {
    logError(error);
    showToast(failureToast(error));
  } finally {
    starting = false;
  }
}

/** Cancels the running job; what is finished stays and the next one goes on from there. */
export function cancelFaces(): void {
  const { job } = useFaceStore.getState();
  if (!job || job.cancelling) return;
  useFaceStore.setState({ job: { ...job, cancelling: true } });
  void run(commands.cancelJob(job.id)).then((done) => {
    // Refused (and reported): the button works again.
    const now = useFaceStore.getState().job;
    if (done === undefined && now?.id === job.id)
      useFaceStore.setState({ job: { ...now, cancelling: false } });
  });
}

/**
 * After an effect that reads faces went on `clips`: finds those not found yet. The clips whose
 * faces are there from an earlier effect need nothing.
 */
export async function findFacesFor(clips: readonly ClipId[]): Promise<void> {
  const { states, job } = useFaceStore.getState();
  const kindOf = (id: ClipId) => states.get(id)?.kind;
  const wanted = itemsOf(clips).filter(({ clip }) => !["ready", "preparing"].includes(kindOf(clip.id) ?? ""));
  // While another job runs the section shows its own "Find faces".
  if (wanted.length > 0 && !job) await findFaces(wanted.map(({ clip }) => clip.id));
}

// ── Edits ─────────────────────────────────────────────────────────────────────────────────────

const worked = (result: unknown) => result !== undefined;

/** The switch of one effect: a clip switched off keeps its settings. */
export async function setRetouch(
  clips: readonly ClipId[],
  effect: RetouchEffect,
  on: boolean,
): Promise<void> {
  const items = itemsOf(clips);
  const refs = items.flatMap(({ clip }) => {
    const instance = instanceOf(clip, effect);
    return instance && instance.enabled !== on ? [{ clip: clip.id, effect: instance.id }] : [];
  });
  const without = on ? items.filter(({ clip }) => !instanceOf(clip, effect)).map(({ clip }) => clip.id) : [];
  if (refs.length > 0 && !worked(await run(commands.setEffectEnabled(refs, on)))) return;
  if (without.length > 0 && !worked(await run(commands.addEffect(without, effect, null, null)))) return;
  if (on && effect !== BODY_ID && refs.length + without.length > 0) await findFacesFor(clips);
}

/** A makeup preset: all colours and strengths in one undo step (keyframes of them go away). */
export async function applyMakeup(clips: readonly ClipId[], preset: MakeupPreset): Promise<void> {
  const ids = itemsOf(clips).map(({ clip }) => clip.id);
  if (ids.length === 0) return;
  const params = { ...MAKEUP_PRESETS[preset] };
  if (worked(await run(commands.addEffect(ids, MAKEUP_ID, { params }, null)))) await findFacesFor(ids);
}

/** "Apply to all": the clip's effect, as it is at the playhead, on every clip of the video tracks. */
export async function applyRetouchToAll(clip: ClipId, effect: RetouchEffect): Promise<void> {
  const [item] = itemsOf([clip]);
  const instance = item && instanceOf(item.clip, effect);
  if (!instance) return;
  const source = { clip, effect: instance.id };
  if (!worked(await run(commands.applyEffectToAll(source, playheadStore.getState().time)))) return;
  if (!useFaceStore.getState().job) await findFaces([]);
}

// ── Sync ──────────────────────────────────────────────────────────────────────────────────────

/**
 * Mirrors Rust's states and the job's progress; a job that was running before a webview reload is
 * followed again. Start it once from `App`; returns the cleanup.
 */
export function startFaceSync(): () => void {
  let disposed = false;
  const { reportError } = useAppStore.getState();
  const subscriptions = [
    events.cutoutStatesChanged.listen((e) => applyFaceStates(e.payload)),
    events.jobProgress.listen((e) => faceProgress(e.payload)),
  ];
  // Subscribed first, so no change is missed in between; the store drops the older states.
  void Promise.all(subscriptions)
    .then(async () => {
      if (disposed) return;
      applyFaceStates(await commands.getCutoutStates());
      const { jobs } = await commands.listJobs();
      const job = jobs.find((each) => each.kind === "faceAnalysis");
      if (job && !starting && !useFaceStore.getState().job) follow(job.id, job.progress ?? null);
    })
    .catch(reportError);
  return () => {
    disposed = true;
    for (const subscription of subscriptions) {
      void subscription.then((stop) => stop()).catch(() => undefined);
    }
  };
}
