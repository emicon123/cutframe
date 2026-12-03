/**
 * Easing presets and the custom curve editor's geometry (F2.59, F2.60; design `effects.md` §4.3).
 * The named curves are the CSS cubic-bezier constants Rust uses; the editor only draws them and
 * produces `{ bezier: { x1, y1, x2, y2 } }`. Pure.
 */
import type { Easing } from "@/bindings";

/** The preset buttons, in order. */
export const EASING_PRESETS = ["linear", "easeIn", "easeOut", "easeInOut", "hold"] as const;

export type EasingPreset = (typeof EASING_PRESETS)[number];

/** A curve's two control points; the ends are (0, 0) and (1, 1). */
export type Bezier = { x1: number; y1: number; x2: number; y2: number };

/** The named curves as control points (CSS `linear`, `ease-in`, `ease-out`, `ease-in-out`). */
export const PRESET_BEZIER: Readonly<Record<Exclude<EasingPreset, "hold">, Bezier>> = {
  linear: { x1: 0, y1: 0, x2: 1, y2: 1 },
  easeIn: { x1: 0.42, y1: 0, x2: 1, y2: 1 },
  easeOut: { x1: 0, y1: 0, x2: 0.58, y2: 1 },
  easeInOut: { x1: 0.42, y1: 0, x2: 0.58, y2: 1 },
};

/** The preset an easing is, or `custom` for a Bézier of the user's. */
export function easingKind(easing: Easing): EasingPreset | "custom" {
  return typeof easing === "string" ? easing : "custom";
}

/** The control points the editor shows for `easing`; `null` for `hold` (a step). */
export function bezierOf(easing: Easing): Bezier | null {
  if (easing === "hold") return null;
  if (typeof easing === "string") return PRESET_BEZIER[easing];
  const { x1, y1, x2, y2 } = easing.bezier;
  return { x1: x1 ?? 0, y1: y1 ?? 0, x2: x2 ?? 1, y2: y2 ?? 1 };
}

export function sameEasing(a: Easing, b: Easing): boolean {
  if (typeof a === "string" || typeof b === "string") return a === b;
  return (
    a.bezier.x1 === b.bezier.x1 &&
    a.bezier.y1 === b.bezier.y1 &&
    a.bezier.x2 === b.bezier.x2 &&
    a.bezier.y2 === b.bezier.y2
  );
}

/** The easing every keyframe in `list` has; `null` when they differ or the list is empty. */
export function sharedEasing(list: readonly Easing[]): Easing | null {
  const [first] = list;
  if (first === undefined) return null;
  return list.every((easing) => sameEasing(easing, first)) ? first : null;
}

/**
 * The vertical range of the editor's graph, in curve values. The model allows `y` in `-1..=2`;
 * the editor shows (and lets handles reach) half a unit of overshoot each way.
 */
export const GRAPH_Y_MIN = -0.5;
export const GRAPH_Y_MAX = 1.5;

const clamp = (value: number, min: number, max: number) => Math.min(max, Math.max(min, value));
/** Three decimals: enough for a curve, and the value sent is the value shown. */
const round = (value: number) => Math.round(value * 1000) / 1000 + 0;

/** Control points inside what the model accepts and the graph shows: `x` in `0..=1`, `y` in the graph. */
export function clampBezier({ x1, y1, x2, y2 }: Bezier): Bezier {
  return {
    x1: round(clamp(x1, 0, 1)),
    y1: round(clamp(y1, GRAPH_Y_MIN, GRAPH_Y_MAX)),
    x2: round(clamp(x2, 0, 1)),
    y2: round(clamp(y2, GRAPH_Y_MIN, GRAPH_Y_MAX)),
  };
}

/** The easing for edited control points: a named curve when they are exactly one, else a custom Bézier. */
export function easingFromBezier(points: Bezier): Easing {
  const b = clampBezier(points);
  for (const [name, preset] of Object.entries(PRESET_BEZIER))
    if (preset.x1 === b.x1 && preset.y1 === b.y1 && preset.x2 === b.x2 && preset.y2 === b.y2)
      return name as EasingPreset;
  return { bezier: b };
}

/** The graph's square plot area: `size` px with `pad` px around it inside the SVG. */
export type GraphBox = { size: number; pad: number };

/** A curve point (time `x`, value `y`) → SVG coordinates (y grows down). */
export function toGraph(x: number, y: number, { size, pad }: GraphBox): { gx: number; gy: number } {
  const span = GRAPH_Y_MAX - GRAPH_Y_MIN;
  return { gx: pad + x * size, gy: pad + ((GRAPH_Y_MAX - y) / span) * size };
}

/** SVG coordinates → a curve point, clamped into the plot (`x` in `0..=1`, `y` in the graph range). */
export function fromGraph(gx: number, gy: number, { size, pad }: GraphBox): { x: number; y: number } {
  const span = GRAPH_Y_MAX - GRAPH_Y_MIN;
  return {
    x: clamp((gx - pad) / size, 0, 1),
    y: clamp(GRAPH_Y_MAX - ((gy - pad) / size) * span, GRAPH_Y_MIN, GRAPH_Y_MAX),
  };
}

/** The SVG path of the curve `easing` in `box` (a step for `hold`). */
export function curvePath(easing: Easing, box: GraphBox): string {
  const start = toGraph(0, 0, box);
  const end = toGraph(1, 1, box);
  const points = bezierOf(easing);
  if (!points) return `M ${start.gx} ${start.gy} H ${end.gx} V ${end.gy}`;
  const c1 = toGraph(points.x1, points.y1, box);
  const c2 = toGraph(points.x2, points.y2, box);
  return `M ${start.gx} ${start.gy} C ${c1.gx} ${c1.gy} ${c2.gx} ${c2.gy} ${end.gx} ${end.gy}`;
}
