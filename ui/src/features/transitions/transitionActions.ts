/**
 * Transition actions (task 0550, F2.21-F2.27): each user action is one command and one history
 * entry, except "Apply to all cuts" with changed parameters (one `setTransition` plus one
 * `setTransitionParam` commit per changed parameter; the bindings have no command that copies a
 * whole transition). The transition lives on the clip before its cut.
 */
import { commands, type ClipId, type EditPhase, type ParamValue, type Time } from "@/bindings";
import { applyToAllClips, locateCut } from "@/features/timeline/transitions";
import { beginGesture } from "@/ipc/gesture";
import { run } from "@/stores/appStore";
import { useProjectStore } from "@/stores/projectStore";
import { setCutSelection } from "@/stores/selectionStore";

const tracks = () => useProjectStore.getState().state?.project.tracks ?? [];

/**
 * Puts the transition package `effect` on the cut after `clip` (a library drop or click, or a tile
 * in the inspector) and selects that cut, so the inspector shows it.
 */
export function applyTransition(clip: ClipId, effect: string): void {
  void run(commands.setTransition([clip], effect, null)).then((done) => {
    if (done !== undefined) setCutSelection({ clip });
  });
}

/** Removes the transition after `clip` (Delete on a selected transition, or "Remove"). */
export function removeTransition(clip: ClipId): void {
  void run(commands.setTransition([clip], null, null));
}

/** The sender of the duration (edge drag or typed seconds): absolute durations with a phase. */
export function transitionDurationSender(clip: ClipId) {
  return (duration: Time, phase: EditPhase) => commands.setTransitionDuration(clip, duration, phase);
}

/** The sender of one parameter of the transition after `clip`. */
export function transitionParamSender(clip: ClipId, param: string) {
  return (value: ParamValue, phase: EditPhase) => commands.setTransitionParam([clip], param, value, phase);
}

/**
 * "Apply to all cuts" (F2.25): the transition after `clip` (package and duration) on every cut of
 * its track, then its changed parameters. Durations that do not fit are clamped by Rust.
 */
export async function applyTransitionToAll(clip: ClipId): Promise<void> {
  const transition = locateCut(tracks(), clip)?.left.transition;
  if (!transition) return;
  const clips = applyToAllClips(tracks(), clip);
  if (clips.length === 0) return;
  const done = await run(commands.setTransition(clips, transition.effect.id, transition.duration));
  if (done === undefined) return;
  for (const [param, value] of Object.entries(transition.params)) {
    await beginGesture<ParamValue>((v, phase) => commands.setTransitionParam(clips, param, v, phase)).commit(
      value,
    );
  }
}
