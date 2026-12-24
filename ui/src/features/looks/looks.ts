/**
 * Filters, adjustments and LUTs in the UI (F2.28-F2.37, design `effects.md` "Task 0540
 * decisions" §J): which instance of a clip is its filter or its `adjust`, how the Adjust tab
 * groups the package's parameters, slider scaling, keyframe diamonds of effect parameters, where a
 * library drop lands, and the missing-LUT count of the export dialog. Pure; Rust owns the model
 * and evaluates keyframes (the UI never interpolates).
 */
import type {
  AnimRef,
  ClipId,
  ClipValues,
  EffectInfo_Serialize,
  EffectInstanceView_Serialize,
  EffectKind,
  EffectValues,
  KeyframeRef,
  LutView,
  ParamInfo_Serialize,
  ParamValue,
  Time,
  TrackId,
  TrackKind,
} from "@/bindings";
import { type KeyframeToggle, localKeyTime } from "@/features/keyframes/keyframes";
import { FLICKS_PER_SECOND } from "@/lib/time";

/** The package id of the adjustment set (one per clip, design addendum §A). */
export const ADJUST_ID = "adjust";

/** The parameter id `setEffectParam` and keyframes use for a filter's intensity. */
export const MIX_PARAM = "mix";

/** The kinds of package this task puts on clips: one instance of each per clip. */
export type LookKind = Extract<EffectKind, "filter" | "adjust">;

export const isLookKind = (kind: EffectKind): kind is LookKind => kind === "filter" || kind === "adjust";

/** What the look logic needs of a clip. */
export type LookClip = {
  id: ClipId;
  start: Time;
  duration: Time;
  effects: readonly EffectInstanceView_Serialize[];
};

/** Package id → kind, from the catalog (`listEffects`). */
export type KindMap = ReadonlyMap<string, EffectKind>;

export function kindMap(effects: readonly Pick<EffectInfo_Serialize, "id" | "kind">[] | null): KindMap {
  return new Map((effects ?? []).map((effect) => [effect.id, effect.kind]));
}

/**
 * The kind of an instance's package. A package that is not installed is unknown to the catalog;
 * `adjust` is still recognised by its id so its LUT and values stay visible.
 */
export function instanceKind(instance: EffectInstanceView_Serialize, kinds: KindMap): EffectKind | null {
  return kinds.get(instance.effect.id) ?? (instance.effect.id === ADJUST_ID ? "adjust" : null);
}

/** The clip's instance of `kind` (there is at most one filter and one `adjust`), or `null`. */
export function lookOf(
  clip: Pick<LookClip, "effects">,
  kind: LookKind,
  kinds: KindMap,
): EffectInstanceView_Serialize | null {
  return clip.effects.find((instance) => instanceKind(instance, kinds) === kind) ?? null;
}

/** The instances of `kind` on `clips`, as `EffectInstanceRef`s (clips without one are skipped). */
export function lookRefs(clips: readonly Pick<LookClip, "id" | "effects">[], kind: LookKind, kinds: KindMap) {
  return clips.flatMap((clip) => {
    const instance = lookOf(clip, kind, kinds);
    return instance ? [{ clip: clip.id, effect: instance.id }] : [];
  });
}

/** The filter packages of the catalog, grouped by category in the library's order. */
export function filterGroups(
  effects: readonly EffectInfo_Serialize[],
  categoryOrder: readonly string[],
): { category: string; effects: EffectInfo_Serialize[] }[] {
  const filters = effects.filter((effect) => effect.kind === "filter");
  const present = [...new Set(filters.map((effect) => effect.category))];
  const ordered = [
    ...categoryOrder.filter((category) => present.includes(category)),
    ...present.filter((category) => !categoryOrder.includes(category)).sort(),
  ];
  return ordered.map((category) => ({
    category,
    effects: filters.filter((effect) => effect.category === category),
  }));
}

// ── Adjust tab ──────────────────────────────────────────────────────────────────────────────────

/** The Adjust tab's groups (addendum §A), in display order. */
export const ADJUST_GROUP_IDS = ["light", "colour", "tone", "hsl", "curves", "detail", "lut"] as const;

export type AdjustGroupId = (typeof ADJUST_GROUP_IDS)[number] | "other";

/** The colours of the HSL sliders (`hsl<Colour>Hue`, `Sat`, `Lum`), round the hue circle. */
export const HSL_COLOURS = [
  "Red",
  "Orange",
  "Yellow",
  "Green",
  "Aqua",
  "Blue",
  "Purple",
  "Magenta",
] as const;

export type HslColour = (typeof HSL_COLOURS)[number];

/** The slider parameters of one colour. */
export const hslParams = (colour: HslColour): string[] =>
  ["Hue", "Sat", "Lum"].map((value) => `hsl${colour}${value}`);

const ADJUST_GROUP_PARAMS: Readonly<
  Record<Exclude<(typeof ADJUST_GROUP_IDS)[number], "curves">, readonly string[]>
> = {
  light: ["exposure", "brightness", "contrast"],
  colour: ["temperature", "tint", "saturation"],
  tone: ["highlights", "shadows", "whites", "blacks", "vibrance", "fade"],
  hsl: HSL_COLOURS.flatMap(hslParams),
  detail: ["sharpen", "clarity", "vignette", "grain"],
  lut: ["lutAmount"],
};

export type AdjustGroup = { id: AdjustGroupId; params: ParamInfo_Serialize[] };

/** Only `float` parameters get a slider; curves have their own editor. */
export const isSliderParam = (param: ParamInfo_Serialize): boolean => param.spec.type === "float";

/**
 * The Adjust tab's groups built from the package's parameters: the addendum's groups in their
 * order, then a parameter a newer package added in an "other" group, so it is never hidden. Empty
 * groups are dropped, except LUT, which also holds the LUT picker.
 */
export function adjustGroups(params: readonly ParamInfo_Serialize[]): AdjustGroup[] {
  const sliders = params.filter(isSliderParam);
  const known = new Set(Object.values(ADJUST_GROUP_PARAMS).flat());
  const groups: AdjustGroup[] = ADJUST_GROUP_IDS.map((id) => ({
    id,
    params:
      id === "curves"
        ? params.filter((param) => param.spec.type === "curve")
        : ADJUST_GROUP_PARAMS[id].flatMap((paramId) => sliders.find((param) => param.id === paramId) ?? []),
  }));
  const other = sliders.filter((param) => !known.has(param.id));
  if (other.length > 0) groups.push({ id: "other", params: other });
  return groups.filter((group) => group.id === "lut" || group.params.length > 0);
}

/** How a `float` parameter maps to its slider and number field. */
export type SliderScale = {
  /** Slider range and step, in displayed units (percent shows ×100). */
  min: number;
  max: number;
  step: number;
  /** Model value → displayed number. */
  factor: number;
};

/** The slider of a `float` parameter: `percent` shows ×100 in whole steps, others as they are. */
export function sliderScale(param: Pick<ParamInfo_Serialize, "spec" | "unit">): SliderScale {
  const spec = param.spec.type === "float" ? param.spec : { min: 0, max: 1, step: null };
  const min = spec.min ?? 0;
  const max = spec.max ?? 1;
  const factor = param.unit === "percent" ? 100 : 1;
  const step = spec.step ?? (factor === 100 ? 0.01 : (max - min) / 100);
  return { min: min * factor, max: max * factor, step: step * factor, factor };
}

/** The intensity slider of a filter: 0..100 %. */
export const MIX_SCALE: SliderScale = { min: 0, max: 100, step: 1, factor: 100 };

/** The number field's text: whole displayed units for percent, else two decimals at most. */
export function formatScaled(value: number, scale: SliderScale): string {
  const shown = value * scale.factor;
  return scale.factor === 100 ? String(Math.round(shown)) : String(Number(shown.toFixed(2)));
}

/** Typed text → model value, clamped to the range; `null` when it is not a number. */
export function parseScaled(text: string, scale: SliderScale): number | null {
  const cleaned = text.trim().replace(",", ".").replace(/\s*%$/, "");
  if (cleaned === "") return null;
  const shown = Number(cleaned);
  if (!Number.isFinite(shown)) return null;
  return Math.min(scale.max, Math.max(scale.min, shown)) / scale.factor;
}

const asNumber = (value: ParamValue | undefined, fallback: number): number =>
  typeof value === "number" ? value : fallback;

/** The animated value an instance stores for `param` (`mix` or a parameter id), if any. */
function animatedOf(instance: EffectInstanceView_Serialize, param: string) {
  if (param === MIX_PARAM) return instance.mix;
  return instance.params[param];
}

/** `param` of `instance` has keyframes. */
export function isParamAnimated(instance: EffectInstanceView_Serialize, param: string): boolean {
  return (animatedOf(instance, param)?.keyframes?.length ?? 0) > 0;
}

/** Any filter, `adjust` or effect parameter of `clip` has keyframes (the inspector evaluates it). */
export function hasEffectAnimation(clip: Pick<LookClip, "effects">): boolean {
  return clip.effects.some(
    (instance) =>
      isParamAnimated(instance, MIX_PARAM) ||
      Object.keys(instance.params).some((param) => isParamAnimated(instance, param)),
  );
}

/** The evaluated values of `instance` from an `evaluateClip` result. */
export function instanceValues(
  values: ClipValues | undefined,
  instance: EffectInstanceView_Serialize,
): EffectValues | undefined {
  return values?.effects.find((entry) => entry.effect === instance.id);
}

/**
 * A number parameter as shown: the evaluated value at the playhead when keyframed, else the
 * stored static value, else the manifest default.
 */
export function displayParam(
  instance: EffectInstanceView_Serialize | null,
  param: Pick<ParamInfo_Serialize, "id" | "default">,
  values: EffectValues | undefined,
): number {
  const fallback = asNumber(param.default, 0);
  if (!instance) return fallback;
  if (isParamAnimated(instance, param.id)) return asNumber(values?.params[param.id], fallback);
  return asNumber(instance.params[param.id]?.value, fallback);
}

/** A filter's intensity as shown (0..=1). */
export function displayMix(
  instance: EffectInstanceView_Serialize | null,
  values: EffectValues | undefined,
): number {
  if (!instance) return 1;
  if (isParamAnimated(instance, MIX_PARAM)) return values?.mix ?? instance.mix.value ?? 1;
  return instance.mix.value ?? 1;
}

/**
 * The keyframe diamond of an effect parameter (`mix` or an `adjust` parameter id) for `clips` at
 * the playhead: the same states and click targets as a clip property's diamond
 * (`keyframeToggle`), with `AnimTarget::Effect`. Clips without the instance are skipped.
 */
export function effectKeyframeToggle(
  clips: readonly LookClip[],
  instanceOf: (clip: LookClip) => EffectInstanceView_Serialize | null,
  param: string,
  at: Time,
  frame: number,
): KeyframeToggle {
  const remove: KeyframeRef[] = [];
  const add: AnimRef[] = [];
  let animated = false;
  let outside = false;
  for (const clip of clips) {
    const instance = instanceOf(clip);
    if (!instance) continue;
    const keys = animatedOf(instance, param)?.keyframes ?? [];
    const local = localKeyTime(clip, at, frame);
    if (keys.length > 0) {
      animated = true;
      if (local === null) outside = true;
    }
    if (local === null) continue;
    const target = { kind: "effect" as const, effect: instance.id, param };
    if (keys.some((key) => key.time === local)) remove.push({ clip: clip.id, target, time: local });
    else add.push({ clip: clip.id, target });
  }
  return {
    state: remove.length > 0 ? "on" : animated ? "between" : "static",
    animated,
    disabled: remove.length === 0 && add.length === 0,
    outside,
    remove,
    add: remove.length > 0 ? [] : add,
  };
}

// ── LUTs ────────────────────────────────────────────────────────────────────────────────────────

/** What LUT counting needs of the tracks (any `ProjectView` shape). */
type LutTracks = readonly { clips: readonly { effects: readonly { lut?: string | null }[] }[] }[];

/** The LUT ids the clips' instances use. */
export function lutsInUse(tracks: LutTracks): Set<string> {
  const used = new Set<string>();
  for (const track of tracks)
    for (const clip of track.clips)
      for (const instance of clip.effects) if (instance.lut) used.add(instance.lut);
  return used;
}

/**
 * The export dialog's notice (addendum §B): project LUTs whose file is missing and that some
 * clip uses. Unused entries of the LUT list do not count; a missing LUT renders as none.
 */
export function missingLutsInUse(project: { luts: readonly LutView[]; tracks: LutTracks }): LutView[] {
  const used = lutsInUse(project.tracks);
  return project.luts.filter((lut) => lut.missing && used.has(lut.id));
}

/** The shared LUT of the clips' `adjust` instances: its id (`null` = none), or mixed. */
export function sharedLut(
  clips: readonly Pick<LookClip, "effects">[],
  kinds: KindMap,
): { value: string | null; mixed: boolean } {
  const ids = clips.map((clip) => lookOf(clip, "adjust", kinds)?.lut ?? null);
  const [first = null] = ids;
  return { value: first, mixed: ids.some((id) => id !== first) };
}

// ── Presets ─────────────────────────────────────────────────────────────────────────────────────

/** The longest preset name Rust accepts (addendum §F). */
export const MAX_PRESET_NAME = 64;

/** A typed preset name, trimmed; `null` when Rust would reject it (empty or too long). */
export function presetName(text: string): string | null {
  const name = text.trim();
  return name.length > 0 && name.length <= MAX_PRESET_NAME ? name : null;
}

// ── Auto adjust ─────────────────────────────────────────────────────────────────────────────────

/** Auto adjust analyses a picture: media and freeze clips that draw (addendum §C). */
export function canAutoAdjust(clip: { source: { kind: string }; visual?: unknown }): boolean {
  return (clip.source.kind === "media" || clip.source.kind === "freeze") && clip.visual != null;
}

// ── Library drops and adjustment layers ─────────────────────────────────────────────────────────

/** What a drop target needs of a track. */
export type LookTrack = {
  id: TrackId;
  kind: TrackKind;
  locked: boolean;
  clips: readonly { start: Time; duration: Time }[];
};

/** The length `addAdjustmentClip` gives a new adjustment clip when `duration` is `null` (5 s). */
export const DEFAULT_ADJUSTMENT_DURATION = 5 * FLICKS_PER_SECOND;

/**
 * The adjustment track a new adjustment clip at `start` goes on: the top-most unlocked one with
 * room for `duration` there, or `null` for a new adjustment track at the top (so "Add adjustment
 * layer" reuses a track instead of adding one per click).
 */
export function adjustmentTrackFor(
  tracks: readonly LookTrack[],
  start: Time,
  duration: Time = DEFAULT_ADJUSTMENT_DURATION,
): TrackId | null {
  const end = start + duration;
  const track = tracks.find(
    (candidate) =>
      candidate.kind === "adjustment" &&
      !candidate.locked &&
      candidate.clips.every((clip) => clip.start + clip.duration <= start || clip.start >= end),
  );
  return track?.id ?? null;
}

/** Clips a look goes on: those that draw, and adjustment clips. */
export function acceptsLook(clip: { source: { kind: string }; visual?: unknown }): boolean {
  return clip.visual != null || clip.source.kind === "adjustment";
}

/** What the timeline hit under a dropped library tile, as far as a look cares. */
export type LookDropHit =
  | { kind: "clip"; clip: { id: ClipId; source: { kind: string }; visual?: unknown } }
  /** An empty lane spot (`track` set), the space below the lanes or the ruler (`track` null). */
  | { kind: "empty"; track: LookTrack | null };

/** What a filter or `adjust` dropped on the timeline does. */
export type LookDrop =
  | { kind: "addEffect"; clips: ClipId[] }
  | { kind: "addAdjustmentClip"; track: TrackId | null; start: Time }
  | null;

/**
 * A look dropped on a clip goes on it; on empty space it becomes an adjustment clip at `start`
 * (on the adjustment track under the pointer, or one with room, or a new one). A clip that cannot
 * hold looks (audio) takes nothing.
 */
export function lookDrop(hit: LookDropHit, tracks: readonly LookTrack[], start: Time): LookDrop {
  if (hit.kind === "clip") return acceptsLook(hit.clip) ? { kind: "addEffect", clips: [hit.clip.id] } : null;
  const at = Math.max(0, start);
  if (hit.track?.kind === "adjustment") return { kind: "addAdjustmentClip", track: hit.track.id, start: at };
  return { kind: "addAdjustmentClip", track: adjustmentTrackFor(tracks, at), start: at };
}
