/**
 * Keyframe actions on the selected clips (F2.57-F2.60): add / remove at the playhead, previous /
 * next keyframe, easing, delete and "clear animation". Shared by the inspector, the timeline menu
 * and the keyboard (`editor/actions.ts`). Each edit is one command and one history entry.
 */
import { type AnimRef, commands, type Easing, type KeyframeRef } from "@/bindings";
import { revealTime } from "@/features/timeline/geometry";
import { frameDuration } from "@/lib/time";
import { run } from "@/stores/appStore";
import { clearKeyframeSelection, keyframeSelectionStore } from "@/stores/keyframeSelectionStore";
import { playheadStore, seekTo } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { selectionStore } from "@/stores/selectionStore";
import { setViewport, timelineViewStore } from "@/stores/timelineViewStore";

import {
  adjacentKeyframe,
  type AnimClip,
  animatedTargets,
  clipKeyframeToggle,
  hasAnimation,
  type KeyframeToggle,
  marksAt,
  refsForMarks,
  timelineKeyTimes,
} from "./keyframes";

const project = () => useProjectStore.getState().state?.project;

/** The project's frame length in flicks (0 without a project). */
export function projectFrame(): number {
  const p = project();
  return p ? frameDuration(p.settings.frameRate) : 0;
}

/** The selected clips that can animate (they draw or make sound), in timeline order. */
export function selectedAnimClips(): AnimClip[] {
  const selected = new Set(selectionStore.getState().clips);
  return (project()?.tracks ?? []).flatMap((track) =>
    track.clips.filter((clip) => selected.has(clip.id) && (clip.visual != null || clip.audio != null)),
  );
}

/** Sends what a keyframe toggle decided: removes the keyframes there, or adds them. */
export function applyToggle(toggle: Pick<KeyframeToggle, "remove" | "add">): void {
  const at = playheadStore.getState().time;
  if (toggle.remove.length > 0) void run(commands.removeKeyframes(toggle.remove));
  else if (toggle.add.length > 0) void run(commands.toggleKeyframe(toggle.add, at));
}

/** Add / remove keyframe at the playhead on whole clips (`Alt+K`, the inspector's diamond). */
export function toggleClipKeyframes(clips: readonly AnimClip[] = selectedAnimClips()): void {
  applyToggle(clipKeyframeToggle(clips, playheadStore.getState().time, projectFrame()));
}

/** Previous (`-1`) / next (`1`) keyframe of `clips`, any property: an exact seek there. */
export function jumpToKeyframe(direction: -1 | 1, clips: readonly AnimClip[] = selectedAnimClips()): void {
  const time = adjacentKeyframe(
    timelineKeyTimes(clips),
    playheadStore.getState().time,
    direction,
    projectFrame(),
  );
  if (time === null) return;
  seekTo(time, "exact");
  const { viewport, width } = timelineViewStore.getState();
  if (width > 0) setViewport(revealTime(viewport, width, time));
}

/** Any of `clips` has keyframes (navigation and "clear animation" apply). */
export const anyAnimated = (clips: readonly AnimClip[]): boolean => clips.some(hasAnimation);

/**
 * The keyframes an easing or delete applies to: the selected diamonds of `clips`, or else those
 * at the playhead.
 */
export function targetKeyframes(clips: readonly AnimClip[]): KeyframeRef[] {
  const ids = new Set(clips.map((clip) => clip.id));
  const marks = keyframeSelectionStore.getState().marks.filter((mark) => ids.has(mark.clip));
  const selected = refsForMarks(clips, marks);
  if (selected.length > 0) return selected;
  return refsForMarks(clips, marksAt(clips, playheadStore.getState().time, projectFrame()));
}

export function setEasing(keys: readonly KeyframeRef[], easing: Easing): void {
  if (keys.length > 0) void run(commands.setKeyframeEasing([...keys], easing));
}

/** The selected diamonds' keyframes on the selected clips (Delete while diamonds are selected). */
export function selectedKeyframeRefs(): KeyframeRef[] {
  return refsForMarks(selectedAnimClips(), keyframeSelectionStore.getState().marks);
}

export function deleteSelectedKeyframes(): void {
  const refs = selectedKeyframeRefs();
  if (refs.length === 0) return;
  clearKeyframeSelection();
  void run(commands.removeKeyframes(refs));
}

/** "Clear animation": every keyframe of `targets` goes, each keeps its value at the playhead. */
export function clearAnimation(targets: readonly AnimRef[]): void {
  if (targets.length === 0) return;
  void run(commands.clearAnimation([...targets], playheadStore.getState().time));
}

/** "Clear animation" on whole clips. */
export function clearClipAnimation(clips: readonly AnimClip[]): void {
  clearAnimation(animatedTargets(clips));
}
