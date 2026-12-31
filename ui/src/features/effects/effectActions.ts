/**
 * Effect stack actions (F2.38-F2.43, task 0570; design `effects.md` §4.4): each user action is
 * one command and one history entry; a slider drag is one gesture (ADR-0006).
 */
import { type ClipId, commands, type EditPhase, type EffectInstanceRef, type ParamValue } from "@/bindings";
import { prepareForEffect } from "@/features/cutout/cutoutActions";
import { useLibraryStore } from "@/features/library/libraryStore";
import { findFacesFor } from "@/features/retouch/retouchActions";
import { beginGesture } from "@/ipc/gesture";
import { run } from "@/stores/appStore";
import { playheadStore } from "@/stores/playheadStore";

const playhead = () => playheadStore.getState().time;

/**
 * Appends the package `effect` to the stacks of `clips` (the same effect may be there already). One
 * that reads the clip's cutout or its faces also starts preparing them.
 */
export async function applyEffect(clips: readonly ClipId[], effect: string): Promise<null | undefined> {
  const added = await run(commands.addEffect([...clips], effect, null, null));
  const info = useLibraryStore.getState().effects?.find((each) => each.id === effect);
  if (added !== undefined && info?.matte) prepareForEffect(clips);
  if (added !== undefined && info?.faces) void findFacesFor(clips);
  return added;
}

export function removeEffect(ref: EffectInstanceRef): void {
  void run(commands.removeEffects([ref]));
}

/** Moves the instance to `index` of its clip's whole effect list (`moveTarget`). */
export function moveEffect(ref: EffectInstanceRef, index: number): void {
  void run(commands.moveEffect(ref, index));
}

export function setEffectOn(ref: EffectInstanceRef, enabled: boolean): void {
  void run(commands.setEffectEnabled([ref], enabled));
}

export function resetEffect(ref: EffectInstanceRef): void {
  void run(commands.resetEffect([ref]));
}

/**
 * The sender of one parameter (`mix` for the intensity): an ADR-0006 gesture with the playhead
 * as `at`, so a keyframed parameter gets its keyframe there.
 */
export function effectParamSender(ref: EffectInstanceRef, param: string) {
  return (value: ParamValue, phase: EditPhase): Promise<unknown> =>
    commands.setEffectParam([ref], param, value, playhead(), phase);
}

/** One commit of a parameter (a toggle, a choice). */
export function commitEffectParam(ref: EffectInstanceRef, param: string, value: ParamValue): void {
  void beginGesture(effectParamSender(ref, param)).commit(value);
}
