/**
 * Mask, chroma key, blend mode and split-screen actions (F2.63-F2.66, F2.69; design
 * `compositing.md`). Each user action is one command and one history entry; instance refs are
 * looked up when a value is sent, from the latest project state.
 */
import {
  type BlendMode,
  type ClipId,
  commands,
  type EditPhase,
  type ParamValue,
  type Rgba8,
  type SplitLayout,
} from "@/bindings";
import { run } from "@/stores/appStore";
import { playheadStore } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";

import { CHROMA_KEY_ID, instanceOf, MASK_ID, type MaskShape } from "./mask";

type ClipLike = { id: ClipId; effects: Parameters<typeof instanceOf>[0]["effects"] };

/** The clips `ids` names, from the latest project state. */
function clipsOf(ids: readonly ClipId[]): ClipLike[] {
  const wanted = new Set(ids);
  return (useProjectStore.getState().state?.project.tracks ?? []).flatMap((track) =>
    track.clips.filter((clip) => wanted.has(clip.id)),
  );
}

/** The instances of `effect` on `clips`, and the clips without one. */
function split(clips: readonly ClipId[], effect: string) {
  const current = clipsOf(clips);
  const refs = current.flatMap((clip) => {
    const instance = instanceOf(clip, effect);
    return instance ? [{ clip: clip.id, effect: instance.id }] : [];
  });
  const missing = current.filter((clip) => instanceOf(clip, effect) === null).map((clip) => clip.id);
  return { refs, missing };
}

const playhead = () => playheadStore.getState().time;

/** A shape tile: changes the clips' mask shape, or adds a mask of that shape (on top of the clip's effects). */
export function setMaskShape(clips: readonly ClipId[], shape: MaskShape): void {
  const { refs, missing } = split(clips, MASK_ID);
  if (refs.length > 0) void run(commands.setEffectParam(refs, "shape", shape, playhead(), "commit"));
  if (missing.length > 0) void run(commands.addEffect(missing, MASK_ID, { params: { shape } }, null));
}

/** "None" in the shape row: removes the clips' masks. */
export function removeMask(clips: readonly ClipId[]): void {
  const { refs } = split(clips, MASK_ID);
  if (refs.length > 0) void run(commands.removeEffects(refs));
}

/** "None" for the chroma key: removes it. */
export function removeChromaKey(clips: readonly ClipId[]): void {
  const { refs } = split(clips, CHROMA_KEY_ID);
  if (refs.length > 0) void run(commands.removeEffects(refs));
}

/** Turns the chroma key on: first in the clip's effect stack, so later effects see the keyed picture. */
export function addChromaKey(clips: readonly ClipId[], key?: Rgba8): void {
  const { missing } = split(clips, CHROMA_KEY_ID);
  if (missing.length > 0)
    void run(commands.addEffect(missing, CHROMA_KEY_ID, key ? { params: { key } } : null, 0));
}

/** Resets the instances of `effect` to the package defaults (a mask becomes the default circle). */
export function resetPackage(clips: readonly ClipId[], effect: string): void {
  const { refs } = split(clips, effect);
  if (refs.length > 0) void run(commands.resetEffect(refs));
}

/**
 * The sender of one parameter of the clips' `effect` instances: an ADR-0006 gesture with the
 * playhead as `at` (a keyframed parameter gets its keyframe there). Clips without an instance are
 * skipped.
 */
export function packageParamSender(clips: readonly ClipId[], effect: string, param: string) {
  return (value: ParamValue, phase: EditPhase): Promise<unknown> => {
    const { refs } = split(clips, effect);
    return refs.length > 0
      ? commands.setEffectParam(refs, param, value, playhead(), phase)
      : Promise.resolve();
  };
}

/** One commit of a parameter (a checkbox, a picked colour). */
export function setPackageParam(
  clips: readonly ClipId[],
  effect: string,
  param: string,
  value: ParamValue,
): void {
  const { refs } = split(clips, effect);
  if (refs.length > 0) void run(commands.setEffectParam(refs, param, value, playhead(), "commit"));
}

/** The chroma key's colour picker: the colour of `clip` alone at canvas pixel `point`, set as the key. */
export async function pickKeyColor(clips: readonly ClipId[], clip: ClipId, point: { x: number; y: number }) {
  const color = await run(commands.pickPreviewColor(clip, playhead(), point));
  if (!color) return;
  const { refs, missing } = split(clips, CHROMA_KEY_ID);
  if (refs.length > 0) await run(commands.setEffectParam(refs, "key", color, playhead(), "commit"));
  if (missing.length > 0) addChromaKey(missing, color);
}

/** The blend mode of the clips (F2.63): one command, one history entry. */
export function setBlendMode(clips: readonly ClipId[], blend: BlendMode): void {
  void run(commands.setClipProperty([...clips], { property: "blend", value: blend }, null, "commit"));
}

/** Split screen (F2.69): places the clips into the layout's cells. */
export function applySplitLayout(clips: readonly ClipId[], layout: SplitLayout): void {
  void run(commands.applySplitLayout([...clips], layout));
}
