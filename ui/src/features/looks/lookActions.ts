/**
 * Filter, adjustment and LUT actions (F2.28-F2.37): each user action is one command and one
 * history entry, except the first drag of a slider on a clip without `adjust` (the instance is
 * added first). Instance refs are looked up when a value is sent, from the latest project state,
 * so a slider keeps working after Rust replaced an instance.
 */
import {
  commands,
  type ClipId,
  type EditPhase,
  type LutId,
  type ParamValue,
  type TrackId,
  type Time,
} from "@/bindings";
import { useLibraryStore } from "@/features/library/libraryStore";
import { openDialog } from "@/lib/dialogs";
import { t } from "@/i18n";
import { run } from "@/stores/appStore";
import { playheadStore } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { setSelection } from "@/stores/selectionStore";

import {
  ADJUST_ID,
  adjustmentTrackFor,
  kindMap,
  type LookClip,
  type LookKind,
  lookOf,
  lookRefs,
  MIX_PARAM,
} from "./looks";

const kinds = () => kindMap(useLibraryStore.getState().effects);

/** The clips `ids` names, from the latest project state. */
function clipsOf(ids: readonly ClipId[]): LookClip[] {
  const wanted = new Set(ids);
  return (useProjectStore.getState().state?.project.tracks ?? []).flatMap((track) =>
    track.clips.filter((clip) => wanted.has(clip.id)),
  );
}

const playhead = () => playheadStore.getState().time;

/** Puts the package `effect` on `clips` (a filter or `adjust` replaces the clip's own). */
export function applyLook(clips: readonly ClipId[], effect: string): Promise<null | undefined> {
  return run(commands.addEffect([...clips], effect, null, null));
}

/**
 * A library tile clicked or dropped on clips: a filter replaces the clips' filters; `adjust` is
 * added only where a clip has none, so it never throws away adjustments already made.
 */
export function applyLookPackage(clips: readonly ClipId[], effect: string, kind: LookKind): void {
  if (kind === "filter") {
    void applyLook(clips, effect);
    return;
  }
  const map = kinds();
  const missing = clipsOf(clips)
    .filter((clip) => lookOf(clip, "adjust", map) === null)
    .map((clip) => clip.id);
  if (missing.length > 0) void applyLook(missing, effect);
}

/** "None" in the filter grid: removes the clips' filters. */
export function removeLook(clips: readonly ClipId[], kind: LookKind): void {
  const refs = lookRefs(clipsOf(clips), kind, kinds());
  if (refs.length > 0) void run(commands.removeEffects(refs));
}

/** The eye toggle of the clips' filter or `adjust`. */
export function setLookEnabled(clips: readonly ClipId[], kind: LookKind, enabled: boolean): void {
  const refs = lookRefs(clipsOf(clips), kind, kinds());
  if (refs.length > 0) void run(commands.setEffectEnabled(refs, enabled));
}

/** Reset: the clips' `adjust` back to neutral (the LUT stays, Rust's rule). */
export function resetLook(clips: readonly ClipId[], kind: LookKind): void {
  const refs = lookRefs(clipsOf(clips), kind, kinds());
  if (refs.length > 0) void run(commands.resetEffect(refs));
}

/**
 * The sender of one look parameter's slider, field or curve (`mix` for a filter's intensity): an
 * ADR-0006 gesture with the playhead as `at` (a keyframed parameter gets its keyframe there).
 * Clips that have no instance of `kind` yet get one with the value as a static setting when the
 * value is committed; updates for them are skipped until their instance exists.
 */
export function lookParamSender(clips: readonly ClipId[], kind: LookKind, param: string) {
  return (value: ParamValue, phase: EditPhase): Promise<unknown> => {
    const current = clipsOf(clips);
    const map = kinds();
    const refs = lookRefs(current, kind, map);
    const missing = current.filter((clip) => lookOf(clip, kind, map) === null).map((clip) => clip.id);
    const sends: Promise<unknown>[] = [];
    if (phase === "commit" && missing.length > 0 && kind === "adjust" && param !== MIX_PARAM) {
      sends.push(commands.addEffect(missing, ADJUST_ID, { params: { [param]: value } }, null));
    }
    if (refs.length > 0) sends.push(commands.setEffectParam(refs, param, value, playhead(), phase));
    return Promise.all(sends);
  };
}

/**
 * Before a slider drag on clips without `adjust`: adds a neutral one, so the drag's updates have
 * an instance to change (the drag is then its own undo step).
 */
export function ensureAdjust(clips: readonly ClipId[]): void {
  applyLookPackage(clips, ADJUST_ID, "adjust");
}

/** Auto adjust (F2.32, F4.04): measures the whole clips; keyframed values are keyed at the playhead. */
export function autoAdjust(clips: readonly ClipId[]): Promise<null | undefined> {
  return run(commands.autoAdjust([...clips], playhead()));
}

/** Apply to all (F2.33): the clip's filter or `adjust`, as it is at the playhead, on every video clip. */
export function applyLookToAll(clip: ClipId, kind: LookKind): void {
  const [source] = lookRefs(clipsOf([clip]), kind, kinds());
  if (source) void run(commands.applyEffectToAll(source, playhead()));
}

/** Chooses a project LUT for the clips' `adjust` (`null` clears it). */
export function setLut(clips: readonly ClipId[], lut: LutId | null): void {
  void run(commands.setEffectLut([...clips], lut));
}

const cubeFilters = () => [{ name: t.inspector.adjust.lutFiles, extensions: ["cube"] }];

/** "Import .cube…": picks a file and puts it on the clips' `adjust` (F2.36). */
export async function importLutFile(clips: readonly ClipId[]): Promise<void> {
  const path = await openDialog({ multiple: false, directory: false, filters: cubeFilters() });
  if (typeof path === "string") await run(commands.importLut([...clips], path));
}

/** "Locate…" on a missing LUT: points it at another file. */
export async function locateLut(lut: LutId): Promise<void> {
  const path = await openDialog({ multiple: false, directory: false, filters: cubeFilters() });
  if (typeof path === "string") await run(commands.relinkLut(lut, path));
}

/**
 * "Add adjustment layer": a neutral `adjust` clip at `start` (the playhead by default) on an
 * adjustment track with room, or a new one; it becomes the selection.
 */
export async function addAdjustmentLayer(
  effect: string = ADJUST_ID,
  start: Time = playhead(),
  track?: TrackId | null,
): Promise<void> {
  const tracks = useProjectStore.getState().state?.project.tracks ?? [];
  const target = track === undefined ? adjustmentTrackFor(tracks, start) : track;
  const clip = await run(commands.addAdjustmentClip(target, Math.max(0, start), null, effect, null));
  if (clip) setSelection([clip]);
}
