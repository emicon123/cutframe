/**
 * The Effects tab's view of a clip's effect stack (F2.38-F2.43, task 0570; design `effects.md`
 * §2, §4.4): which instances it lists, where an instance moves to, and the value a parameter
 * shows. `Clip.effects` also holds the clip's filter, `adjust`, mask and chroma key, which have
 * their own tabs; the Effects tab lists only stackable `effect` packages (and instances of
 * packages that are not installed, so they can be removed). Pure; Rust owns the model and
 * evaluates keyframes.
 */
import type {
  EffectInfo_Serialize,
  EffectInstanceView_Serialize,
  EffectKind,
  EffectValues,
  ParamInfo_Serialize,
  ParamValue,
  Vec2,
} from "@/bindings";

import { ADJUST_ID } from "@/features/looks/looks";

/** The kind of the stackable packages this tab lists. */
export const STACK_KIND: EffectKind = "effect";

/** Package id → package, from the catalog (`listEffects`). */
export type Catalog = ReadonlyMap<string, EffectInfo_Serialize>;

export function catalogOf(effects: readonly EffectInfo_Serialize[] | null): Catalog {
  return new Map((effects ?? []).map((effect) => [effect.id, effect]));
}

/** One row of the stack: the instance, its position in `Clip.effects` and its package. */
export type StackEntry = {
  instance: EffectInstanceView_Serialize;
  /** Index in the clip's whole effect list (what `moveEffect` takes). */
  index: number;
  /** `null` when the package is not installed. */
  info: EffectInfo_Serialize | null;
};

/** Whether an instance belongs in the Effects tab. */
function listed(instance: EffectInstanceView_Serialize, catalog: Catalog): boolean {
  const info = catalog.get(instance.effect.id);
  if (!info) return instance.effect.id !== ADJUST_ID;
  return info.kind === STACK_KIND && !info.hidden;
}

/** The rows of the Effects tab, in stack order (the order they render, first to last). */
export function stackEntries(
  clip: { effects: readonly EffectInstanceView_Serialize[] },
  catalog: Catalog,
): StackEntry[] {
  return clip.effects.flatMap((instance, index) =>
    listed(instance, catalog) ? [{ instance, index, info: catalog.get(instance.effect.id) ?? null }] : [],
  );
}

/**
 * Where row `row` goes when moved one row up (-1) or down (+1): the `Clip.effects` index of the
 * neighbouring row, which `moveEffect` uses as the position after the move (the instance takes
 * the neighbour's place, so they swap; instances of other tabs in between keep their order).
 * `null` at either end.
 */
export function moveTarget(entries: readonly StackEntry[], row: number, direction: -1 | 1): number | null {
  const neighbour = entries[row + direction];
  return entries[row] && neighbour ? neighbour.index : null;
}

/** The packages the "Add effect" menu offers: listed `effect` packages, in catalog order. */
export function addableEffects(effects: readonly EffectInfo_Serialize[] | null): EffectInfo_Serialize[] {
  return (effects ?? []).filter((effect) => effect.kind === STACK_KIND && !effect.hidden);
}

/** `param` of `instance` has keyframes. */
function animated(instance: EffectInstanceView_Serialize, param: string): boolean {
  return (instance.params[param]?.keyframes?.length ?? 0) > 0;
}

/**
 * A parameter as shown: the evaluated value at the playhead when keyframed, else the stored
 * static value, else the manifest default. Any parameter type.
 */
export function shownParam(
  instance: EffectInstanceView_Serialize,
  param: Pick<ParamInfo_Serialize, "id" | "default">,
  values: EffectValues | undefined,
): ParamValue {
  if (animated(instance, param.id)) return values?.params[param.id] ?? param.default;
  return instance.params[param.id]?.value ?? param.default;
}

const isPoint = (value: ParamValue): value is Vec2 =>
  typeof value === "object" && value !== null && "x" in value && "y" in value;

/** A point parameter's value (the default's when it is not a point). */
export function asPoint(value: ParamValue, fallback: ParamValue): Vec2 {
  if (isPoint(value)) return value;
  return isPoint(fallback) ? fallback : { x: 0.5, y: 0.5 };
}

/** `point` with one axis replaced (a point is edited one axis at a time). */
export function withAxis(point: Vec2, axis: "x" | "y", value: number): Vec2 {
  return axis === "x" ? { x: value, y: point.y } : { x: point.x, y: value };
}
