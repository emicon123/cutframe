/**
 * The *Auto edit* view of the *Auto* tab (F4.13; design `auto-highlights-edit.md` §8): the media and
 * the song, the settings and the edit Rust would make of them. Rust plans again when the edit is
 * created, so exactly the settings of the reviewed plan are sent.
 */
import { create } from "zustand";

import {
  type AutoEditPlan_Serialize,
  type AutoEditSettings_Serialize,
  type ClipId,
  commands,
  type JobProgress_Deserialize,
  type MediaId,
  type MediaView_Serialize,
  type MomentRef,
} from "@/bindings";
import { t } from "@/i18n";
import { isIpcError, logError } from "@/ipc/errors";
import { coalesced } from "@/ipc/projectQuery";
import { secondsToFlicks } from "@/lib/time";
import { type ProjectState, useProjectStore } from "@/stores/projectStore";

import {
  type AutoJob,
  autoJobProgress,
  cancelAutoJob,
  type JobSlot,
  runAutoJob,
  showAutoError,
} from "./autoJob";

/** *Length*, in seconds; the whole song comes last. */
export const EDIT_LENGTHS = [15, 30, 60] as const;

type AutoEditState = {
  /** Videos and photos, in the order of the media panel. */
  media: readonly MediaId[];
  /** The chosen song; `null` until one is chosen (`songOf` picks one then). */
  music: MediaId | null;
  /** What was analysed last; a new object for every run. */
  analysis: { media: readonly MediaId[]; music: MediaId } | null;
  job: AutoJob | null;
  settings: AutoEditSettings_Serialize;
  /** The edit with the settings it was planned with (the same object as `settings` when it is current). */
  planned: { settings: AutoEditSettings_Serialize; plan: AutoEditPlan_Serialize } | null;
  /** A medium or the song changed since the analysis. */
  stale: boolean;
  creating: boolean;
  /** The clips of the created edit until a setting changes. Undo takes them out of the project. */
  created: readonly ClipId[];
};

const NO_CLIPS: readonly ClipId[] = [];
const NO_RESULT = { analysis: null, planned: null, stale: false, created: NO_CLIPS } as const;

export const useAutoEditStore = create<AutoEditState>()(() => ({
  ...NO_RESULT,
  media: [],
  music: null,
  job: null,
  settings: { pace: "medium", length: secondsToFlicks(30), keepSound: false, excluded: [] },
  creating: false,
}));

const slot: JobSlot = {
  get: () => useAutoEditStore.getState().job,
  set: (job) => useAutoEditStore.setState({ job }),
};

/** The media an auto edit can use of `ids`: videos and photos. */
export const editableMedia = (
  media: readonly MediaView_Serialize[],
  ids: readonly MediaId[],
): MediaView_Serialize[] =>
  ids.flatMap((id) => media.find((item) => item.id === id && item.kind !== "audio") ?? []);

/** The songs of the project, and the one in use: the chosen one, else the first. */
export function songOf(media: readonly MediaView_Serialize[], chosen: MediaId | null) {
  const songs = media.filter((item) => item.kind === "audio");
  return { songs, song: songs.find((item) => item.id === chosen) ?? songs[0] ?? null };
}

// ── Planning ──────────────────────────────────────────────────────────────────────────────────

const planning = coalesced(async () => {
  const { analysis, settings } = useAutoEditStore.getState();
  if (!analysis) return;
  // An answer for an analysis that was replaced or dropped meanwhile is ignored.
  const current = () => useAutoEditStore.getState().analysis === analysis;
  try {
    const plan = await commands.planAutoEdit(settings);
    if (current()) useAutoEditStore.setState({ planned: { settings, plan }, stale: false });
  } catch (error) {
    if (!current()) return;
    if (isIpcError(error) && error.kind === "stale") useAutoEditStore.setState({ stale: true });
    else logError(error);
  }
});

/** Asks for the edit again (once per frame): new settings, or the project changed. */
export const planAgain = (): void => planning.trigger();

export function changeAutoEditSettings(change: Partial<AutoEditSettings_Serialize>): void {
  useAutoEditStore.setState(({ settings }) => ({
    settings: { ...settings, ...change },
    created: NO_CLIPS,
  }));
  planAgain();
}

/** *Use another moment*: the next best one takes the place of `moment`. */
export function excludeMoment(moment: MomentRef): void {
  const { excluded } = useAutoEditStore.getState().settings;
  changeAutoEditSettings({ excluded: [...excluded, moment] });
}

// ── Media and analysis ────────────────────────────────────────────────────────────────────────

/** The media menu: `ids` in the order of the panel; a song among them becomes the music. */
export function chooseAutoEditMedia(media: readonly MediaView_Serialize[], ids: readonly MediaId[]): void {
  const song = media.find((item) => item.kind === "audio" && ids.includes(item.id));
  useAutoEditStore.setState(({ music, settings }) => ({
    ...NO_RESULT,
    media: editableMedia(media, ids).map((item) => item.id),
    music: song?.id ?? music,
    settings: { ...settings, excluded: [] },
  }));
}

export function setMusic(music: MediaId): void {
  useAutoEditStore.setState({ music });
}

export function autoEditProgress(event: JobProgress_Deserialize): void {
  autoJobProgress(slot, event);
}

export const cancelAutoEditAnalysis = (): void => cancelAutoJob(slot);

/** Another project was opened. The pace, length and sound stay. */
export function forgetAutoEdit(): void {
  useAutoEditStore.setState(({ settings }) => ({
    ...NO_RESULT,
    media: [],
    music: null,
    settings: { ...settings, excluded: [] },
  }));
}

/** Looks through `media` and finds the beats of `music`. Moments replaced before are offered again. */
export async function prepareAutoEdit(media: readonly MediaId[], music: MediaId): Promise<void> {
  if (useAutoEditStore.getState().job || media.length === 0) return;
  const end = await runAutoJob(
    slot,
    () => commands.startAutoEditAnalysis([...media], music),
    t.auto.edit.failed,
  );
  if (!end.ok) return;
  useAutoEditStore.setState(({ settings }) => ({
    ...NO_RESULT,
    analysis: { media, music },
    settings: { ...settings, excluded: [] },
  }));
  planAgain();
}

const clipIds = (state: ProjectState | null): ClipId[] =>
  state?.project.tracks.flatMap((track) => track.clips.map((clip) => clip.id)) ?? [];

/** Puts the reviewed edit at the end of the main track, in one undo step (`autoEdit`). */
export async function createAutoEdit(): Promise<void> {
  const { analysis, planned, settings, creating } = useAutoEditStore.getState();
  if (!analysis || creating || planned?.settings !== settings) return;
  useAutoEditStore.setState({ creating: true });
  try {
    const before = new Set(clipIds(useProjectStore.getState().state));
    await commands.createAutoEdit(settings);
    // `project-changed` brings it as well, but may arrive after the command's answer.
    const project = await commands.getProject();
    useProjectStore.getState().apply(project);
    const created = clipIds(project).filter((id) => !before.has(id));
    if (useAutoEditStore.getState().settings === settings) useAutoEditStore.setState({ created });
  } catch (error) {
    const end = showAutoError(error, t.auto.edit.createFailed);
    if (!end.ok && end.stale) useAutoEditStore.setState({ stale: true });
  } finally {
    useAutoEditStore.setState({ creating: false });
  }
}
