/**
 * Split, delete, trim to playhead and clipboard actions (timeline design §4.4–4.8, §6.3). Each one
 * is a single command call with the selection and the playhead passed explicitly; Rust does the
 * edit and pushes the new state through `project-changed`. The deciding logic is pure and tested.
 */
import {
  type ClipId,
  commands,
  type MarkerTarget,
  type MediaId,
  type Rgba8,
  type TrackFlag,
  type TrackId,
} from "@/bindings";
import { t } from "@/i18n";
import { DEFAULT_MARKER_COLOR } from "@/lib/colors";
import { frameDuration } from "@/lib/time";
import { run } from "@/stores/appStore";
import { displayTime, playheadStore, seekTo } from "@/stores/playheadStore";
import { showToast } from "@/stores/toastStore";
import { useProjectStore } from "@/stores/projectStore";
import { clearSelection, selectionStore, setSelection } from "@/stores/selectionStore";
import { setRangeEnd } from "@/stores/timelineViewStore";

import { BEAT_MARKER_COLOR, beatOffset, beatTarget } from "./beatMarker";
import type { GapSelection } from "./gap";
import type { HitTrack } from "./hitTest";
import { findClip, linkToggle } from "./linking";
import { freezesCompound, freezeTarget, mediaKinds, reverseState } from "./retime";
import { clipsBeyond } from "./selection";
import { type CutSelection, locateCut } from "./transitions";

export type DeleteRequest =
  | { kind: "gap"; track: TrackId; at: number }
  | { kind: "clips"; clips: ClipId[]; ripple: boolean }
  /** The transition after `clip` (a selected cut, task 0550). */
  | { kind: "transition"; clip: ClipId };

/**
 * What Delete (or Shift+Delete with `ripple`) removes: the selected gap, else the transition of
 * the selected cut (plain Delete only), else the selected clips.
 */
export function deleteRequest(
  selection: { clips: readonly ClipId[]; gap: GapSelection | null; cut?: CutSelection | null },
  ripple: boolean,
): DeleteRequest | null {
  if (selection.gap) return { kind: "gap", ...selection.gap };
  if (selection.cut) return ripple ? null : { kind: "transition", clip: selection.cut.clip };
  if (selection.clips.length > 0) return { kind: "clips", clips: [...selection.clips], ripple };
  return null;
}

/**
 * Where the playhead goes after Q (delete left of the playhead): on the magnetic main track the
 * trimmed clip keeps its start and the content that was at `at` moves there, so the playhead
 * follows it. `null` when it stays (not magnetic, or no main-track clip is trimmed). The trimmed
 * clip is a selected main-track clip under `at`, or with no selection the main-track clip there.
 */
export function playheadAfterTrimLeft(
  project: { tracks: readonly HitTrack[]; mainTrack: TrackId; magnetic: boolean },
  selected: readonly ClipId[],
  at: number,
): number | null {
  if (!project.magnetic) return null;
  const main = project.tracks.find((track) => track.id === project.mainTrack);
  const clip = main?.clips.find(
    (c) => (selected.length === 0 || selected.includes(c.id)) && c.start < at && at < c.start + c.duration,
  );
  return clip ? clip.start : null;
}

const selectedClips = () => [...selectionStore.getState().clips];
const playhead = () => playheadStore.getState().time;

/** Selects the clips a command created; nothing on failure (`run` already reported it). */
const selectCreated = (ids: ClipId[] | undefined) => {
  if (ids) setSelection(ids);
};

/** Ctrl+B: the selected clips, or every clip under the playhead; selects the right halves. */
export async function splitAtPlayhead() {
  selectCreated(await run(commands.splitClips(selectedClips(), playhead())));
}

/** Delete / Shift+Delete: the selected gap, or the selected clips (with or without ripple). */
export async function deleteSelection(ripple: boolean) {
  const request = deleteRequest(selectionStore.getState(), ripple);
  if (!request) return;
  if (request.kind === "gap") {
    const done = await run(commands.deleteGap(request.track, request.at));
    if (done !== undefined) clearSelection();
  } else if (request.kind === "transition") {
    // A bare cut has nothing to delete.
    const tracks = useProjectStore.getState().state?.project.tracks ?? [];
    if (locateCut(tracks, request.clip)?.left.transition)
      await run(commands.setTransition([request.clip], null, null, null));
  } else {
    await run(commands.deleteClips(request.clips, request.ripple));
  }
}

/** Q (`left`) / W (`right`): delete the part of the selected clips (or the main clip) past the playhead. */
export async function trimToPlayhead(side: "left" | "right") {
  const clips = selectedClips();
  const at = playhead();
  const project = useProjectStore.getState().state?.project;
  const target = side === "left" && project ? playheadAfterTrimLeft(project, clips, at) : null;
  const done = await run(commands.trimToPlayhead(clips, at, side));
  if (done !== undefined && target !== null) seekTo(target, "exact");
}

/**
 * F3.75 (Alt+arrows): moves the selected clips by `frames` frames and/or `tracks` tracks as one
 * undoable command, so the timeline is editable without a pointer. The first selected clip is the
 * anchor; Rust rejects an invalid target with an error toast. Nothing happens at the timeline start
 * or when there is no track of the same kind in that direction.
 */
export async function nudgeSelection(frames: number, tracks: number) {
  const project = useProjectStore.getState().state?.project;
  const selected = selectedClips();
  const anchor = selected[0];
  if (!project || anchor === undefined) return;
  const found = findClip(project.tracks, anchor);
  if (!found) return;
  const index = project.tracks.indexOf(found.track);
  const target = tracks === 0 ? found.track : project.tracks[index + tracks];
  if (!target || target.kind !== found.track.kind) return;
  const frame = frameDuration(project.settings.frameRate);
  const start = Math.max(0, found.clip.start + frames * frame);
  if (start === found.clip.start && target.id === found.track.id) return;
  await run(commands.moveClips(selected, anchor, start, { kind: "existing", track: target.id }, "commit"));
}

export async function copySelection() {
  await run(commands.copyClips(selectedClips()));
}

export async function cutSelection() {
  await run(commands.cutClips(selectedClips()));
}

/** Ctrl+V at the playhead; selects the pasted clips. */
export async function pasteAtPlayhead() {
  selectCreated(await run(commands.pasteClips(playhead())));
}

/** Ctrl+D: copies of the selection right after it; selects them. */
export async function duplicateSelection() {
  selectCreated(await run(commands.duplicateClips(selectedClips())));
}

export async function toggleMagnetic() {
  const magnetic = useProjectStore.getState().state?.project.magnetic;
  if (magnetic === undefined) return;
  await run(commands.setMagnetic(!magnetic));
}

/** The link toggle (F1.49): unlinks the selection when it holds a linked clip, else links it. */
export async function toggleLinkSelection() {
  const clips = selectedClips();
  const tracks = useProjectStore.getState().state?.project.tracks ?? [];
  const next = linkToggle(tracks, clips);
  if (next === "link") await run(commands.linkClips(clips));
  else if (next === "unlink") await run(commands.unlinkClips(clips));
}

/** Ctrl+G: groups the selection; Rust adds the companions and merges groups it touches. */
export async function groupSelection() {
  await run(commands.groupClips(selectedClips()));
}

/** Ctrl+Shift+G: dissolves the groups of the selected clips. */
export async function ungroupSelection() {
  await run(commands.ungroupClips(selectedClips()));
}

/** F1.50: moves the sound of the selected video clips to linked audio clips; selects those. */
export async function detachSelectedAudio() {
  selectCreated(await run(commands.detachAudio(selectedClips())));
}

/**
 * F1.82 (Shift+F): inserts a still of the frame under the playhead and selects it. Freezes the
 * selected video clip when exactly one is selected under the playhead, else Rust picks the
 * main-track clip there.
 */
export async function freezeAtPlayhead() {
  const project = useProjectStore.getState().state?.project;
  const at = playhead();
  const clip = project ? freezeTarget(project.tracks, mediaKinds(project.media), selectedClips(), at) : null;
  if (project && freezesCompound(project, selectedClips(), clip, at)) {
    showToast({
      tone: "info",
      text: t.timeline.compound.freezeRefused,
      detail: t.timeline.compound.openInstead,
    });
    return;
  }
  const created = await run(commands.insertFreezeFrame(clip, at));
  if (created !== undefined) setSelection([created]);
}

/** F1.81: plays the selected clips (and their linked members) backwards, or forwards again. */
export async function toggleReverseSelection() {
  const clips = selectedClips();
  const project = useProjectStore.getState().state?.project;
  const state = project ? reverseState(project.tracks, mediaKinds(project.media), clips) : null;
  if (state) await run(commands.setClipReverse(clips, !state.reversed));
}

/** F1.51: points `clip` at `media`, keeping its place, length and properties. */
export async function replaceClipMedia(clip: ClipId, media: MediaId): Promise<boolean> {
  return (await run(commands.replaceClipMedia(clip, media))) !== undefined;
}

/** F1.52: mute, hide or lock a track. */
export async function setTrackFlag(track: TrackId, flag: TrackFlag, value: boolean) {
  await run(commands.setTrackFlag(track, flag, value));
}

/** F1.53: moves a track to its final `index` (Rust clamps it into the track's section). */
export async function moveTrack(track: TrackId, index: number) {
  await run(commands.moveTrack(track, index));
}

export async function removeTrack(track: TrackId) {
  await run(commands.removeTrack(track));
}

/**
 * F2.88: a timeline marker at the playhead. The returned id is unused today; the panel lists the
 * markers from the project state Rust pushes back.
 */
export async function addTimelineMarker(label = "", color: Rgba8 = DEFAULT_MARKER_COLOR) {
  await run(commands.addMarker({ kind: "project" }, playhead(), label, color));
}

/** F2.89: a marker inside `clip` at `at`, the playhead's offset from the clip's start. */
export async function addClipMarker(
  clip: ClipId,
  at: number,
  label = "",
  color: Rgba8 = DEFAULT_MARKER_COLOR,
) {
  const target: MarkerTarget = { kind: "clip", clip };
  await run(commands.addMarker(target, Math.max(0, at), label, color));
}

/**
 * F2.85 (**B**): a beat marker on the audio clip under the playhead, at the playhead as drawn (it
 * is extrapolated between ticks while playing, so taps land where the user hears them). One
 * `addMarker` per tap; a toast when no clip with sound is under the playhead.
 */
export async function addBeatMarker() {
  const project = useProjectStore.getState().state?.project;
  if (!project) return;
  const at = displayTime(playheadStore.getState(), performance.now(), project.duration);
  const clip = beatTarget(project.tracks, project.mainTrack, selectedClips(), at);
  if (!clip) {
    showToast({ tone: "info", text: t.edit.noAudioClipAtPlayhead });
    return;
  }
  await addClipMarker(clip.id, beatOffset(clip, at), "", BEAT_MARKER_COLOR);
}

/** F2.88/F2.89: removes a timeline marker or one of a clip's markers. */
export async function removeMarker(target: MarkerTarget, marker: string) {
  await run(commands.removeMarker(target, marker));
}

/** F2.88/F2.89: changes a marker's label, colour or time; `null` leaves a field alone. */
export async function updateMarker(
  target: MarkerTarget,
  marker: string,
  time: number | null,
  label: string | null,
  color: Rgba8 | null,
) {
  await run(commands.updateMarker(target, marker, time, label, color));
}

/** F2.92: renames a clip; Rust trims the name and rejects an empty one. */
export async function renameClip(clip: ClipId, name: string) {
  await run(commands.renameClip(clip, name));
}

/** F2.92: sets or clears a clip's label colour. */
export async function setClipColor(clip: ClipId, color: Rgba8 | null) {
  await run(commands.setClipColor(clip, color));
}

/** F2.94: sets a clip's length; Rust clamps it to the media and the neighbouring clips. */
export async function setClipDuration(clip: ClipId, duration: number) {
  await run(commands.setClipDuration(clip, duration));
}

/** F2.96: copies a clip's visual and audio properties into the session's attribute clipboard. */
export async function copyClipAttributes(clip: ClipId) {
  await run(commands.copyClipAttributes(clip));
}

/** F2.96: applies the attribute clipboard to `clips` (one history entry). */
export async function pasteClipAttributes(clips: readonly ClipId[]) {
  if (clips.length > 0) await run(commands.pasteClipAttributes([...clips]));
}

/** F2.98: adds the clips from the playhead forward (1) or backward (-1) to the selection. */
export function selectBeyondPlayhead(direction: 1 | -1) {
  const tracks = useProjectStore.getState().state?.project.tracks ?? [];
  const current = selectionStore.getState().clips;
  setSelection(clipsBeyond(tracks, current, playhead(), direction));
}

/** F2.97: marks the in (`edge: "in"`) or out point at the playhead. */
export function markRange(edge: "in" | "out") {
  setRangeEnd(edge, playhead());
}
