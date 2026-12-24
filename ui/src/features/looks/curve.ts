/**
 * The curves of the `adjust` package in the UI (F3.26, design `curves-hsl.md` §3, §6) as pure
 * functions on control points in the unit square: what a neutral curve shows, edits that stay
 * inside `setEffectParam`'s limits, and the drawn line. Rust owns the curve that renders;
 * `sampleCurve` draws the same one, held to it by the shared `curve-samples.json`.
 */
import type { CurveDomain, ParamValue } from "@/bindings";
import { clamp } from "@/features/inspector/values";

/** A control point (the bindings' `Vec2` without its `null` for non-finite numbers). */
export type ControlPoint = { x: number; y: number };

export const CURVE_MAX_POINTS = 16;
/** The smallest distance in `x` between neighbours. */
export const CURVE_MIN_STEP = 0.01;
/** The y of "no change" on a hue or brightness curve; a drag this close to it snaps. */
export const NO_CHANGE = 0.5;
const DETENT = 0.02;
/** Arrow-key steps: 1/50 of an axis, a tenth of that with Shift. */
const KEY_STEP = 0.02;

/**
 * The points a neutral curve shows. A hue curve starts with one per main colour, so pulling one up
 * changes that colour and not all of them.
 */
const NEUTRAL: Readonly<Record<CurveDomain, readonly ControlPoint[]>> = {
  tone: [
    { x: 0, y: 0 },
    { x: 1, y: 1 },
  ],
  hue: [0, 0.1667, 0.3333, 0.5, 0.6667, 0.8333].map((x) => ({ x, y: NO_CHANGE })),
  luma: [0, 0.5, 1].map((x) => ({ x, y: NO_CHANGE })),
};

const same = (a: readonly ControlPoint[], b: readonly ControlPoint[]) =>
  a.length === b.length && a.every((p, i) => p.x === b[i]?.x && p.y === b[i].y);

/** The points a stored value shows; the neutral ones for an empty (or no) curve. */
export function shownPoints(domain: CurveDomain, value: ParamValue | undefined): readonly ControlPoint[] {
  if (!Array.isArray(value) || value.length === 0) return NEUTRAL[domain];
  return value.map(({ x, y }) => ({ x: x ?? 0, y: y ?? 0 }));
}

/** What to store for `points`: nothing when they are the neutral ones. */
export function storedPoints(domain: CurveDomain, points: readonly ControlPoint[]): ControlPoint[] {
  return same(points, NEUTRAL[domain]) ? [] : [...points];
}

const round = (value: number) => Math.round(value * 10_000) / 10_000;

/** The first and last point of a curve that does not wrap: they cannot be removed. */
export function isFixedPoint(domain: CurveDomain, points: readonly ControlPoint[], index: number): boolean {
  return domain !== "hue" && (index === 0 || index === points.length - 1);
}

/** `points` with point `index` at (`x`, `y`), kept between its neighbours and in the square. */
export function movePoint(
  domain: CurveDomain,
  points: readonly ControlPoint[],
  index: number,
  x: number,
  y: number,
): ControlPoint[] {
  const wrapped = (at: number, by: number) => (domain === "hue" ? (points.at(at)?.x ?? 0) + by : undefined);
  const before = points[index - 1]?.x ?? wrapped(-1, -1) ?? -1;
  const after = points[index + 1]?.x ?? wrapped(0, 1) ?? 2;
  const lowest = Math.max(0, before + CURVE_MIN_STEP);
  const highest = Math.min(1, after - CURVE_MIN_STEP);
  return points.map((point, i) =>
    i === index ? { x: round(clamp(x, lowest, highest)), y: round(clamp(y, 0, 1)) } : point,
  );
}

/** `movePoint` for the pointer: a hue or brightness curve snaps to "no change". */
export function dragPoint(
  domain: CurveDomain,
  points: readonly ControlPoint[],
  index: number,
  x: number,
  y: number,
): ControlPoint[] {
  const snaps = domain !== "tone" && Math.abs(y - NO_CHANGE) <= DETENT;
  return movePoint(domain, points, index, x, snaps ? NO_CHANGE : y);
}

/**
 * `points` with a new one at `x` (at `y`, or on the curve without one) and its index; `null` when
 * the curve is full or a neighbour is in the way.
 */
export function insertPoint(
  domain: CurveDomain,
  points: readonly ControlPoint[],
  x: number,
  y?: number,
): { points: ControlPoint[]; index: number } | null {
  if (points.length >= CURVE_MAX_POINTS) return null;
  const at = round(clamp(x, 0, 1));
  const distance = (p: ControlPoint) => {
    const direct = Math.abs(p.x - at);
    return domain === "hue" ? Math.min(direct, 1 - direct) : direct;
  };
  if (points.some((p) => distance(p) < CURVE_MIN_STEP)) return null;
  const found = points.findIndex((p) => p.x > at);
  const index = found < 0 ? points.length : found;
  const point = { x: at, y: round(clamp(y ?? sampleCurve(domain, points, at), 0, 1)) };
  return { points: [...points.slice(0, index), point, ...points.slice(index)], index };
}

/** The middle of the widest gap between points: where the button adds one. */
export function widestGap(points: readonly ControlPoint[]): number {
  let widest = 0;
  let middle = 0.5;
  points.forEach((point, i) => {
    const gap = point.x - (points[i - 1]?.x ?? point.x);
    // Equal gaps differ by rounding; the first one wins.
    if (gap <= widest + CURVE_MIN_STEP) return;
    widest = gap;
    middle = point.x - gap / 2;
  });
  return middle;
}

/** `points` without point `index`; `null` when it has to stay. */
export function removePoint(
  domain: CurveDomain,
  points: readonly ControlPoint[],
  index: number,
): ControlPoint[] | null {
  if (isFixedPoint(domain, points, index) || points.length <= 2) return null;
  return points.filter((_, i) => i !== index);
}

/** `points` after `key` on point `index` (arrows, Home / End); `null` for other keys. */
export function nudgePoint(
  domain: CurveDomain,
  points: readonly ControlPoint[],
  index: number,
  key: string,
  fine: boolean,
): ControlPoint[] | null {
  const point = points[index];
  if (!point) return null;
  const step = KEY_STEP * (fine ? 0.1 : 1);
  const to = (x: number, y: number) => movePoint(domain, points, index, x, y);
  switch (key) {
    case "ArrowLeft":
      return to(point.x - step, point.y);
    case "ArrowRight":
      return to(point.x + step, point.y);
    case "ArrowDown":
      return to(point.x, point.y - step);
    case "ArrowUp":
      return to(point.x, point.y + step);
    case "Home":
      return to(point.x, 0);
    case "End":
      return to(point.x, 1);
    default:
      return null;
  }
}

// ── The line ────────────────────────────────────────────────────────────────────────────────────

/** The PCHIP slope at an end of a curve: the limited three-point formula. */
function endSlope(h0: number, h1: number, d0: number, d1: number): number {
  const slope = ((2 * h0 + h1) * d0 - h0 * d1) / (h0 + h1);
  if (slope * d0 <= 0) return 0;
  return d0 * d1 <= 0 && Math.abs(slope) > 3 * Math.abs(d0) ? 3 * d0 : slope;
}

/** The slope at knot `i`: the weighted harmonic mean of the secants, 0 at a local extreme. */
function slopeAt(knots: readonly ControlPoint[], i: number): number {
  const secant = (j: number): [number, number] | null => {
    const [a, b] = [knots[j], knots[j + 1]];
    return a && b ? [b.x - a.x, (b.y - a.y) / (b.x - a.x)] : null;
  };
  const left = secant(i - 1);
  const right = secant(i);
  if (left && right) {
    const [[h0, d0], [h1, d1]] = [left, right];
    if (d0 * d1 <= 0) return 0;
    const [w0, w1] = [2 * h1 + h0, h1 + 2 * h0];
    return (w0 + w1) / (w0 / d0 + w1 / d1);
  }
  const near = left ?? right;
  const far = left ? secant(i - 2) : secant(i + 1);
  if (!near) return 0;
  return far ? endSlope(near[0], far[0], near[1], far[1]) : near[1];
}

/** The curve's value at `x` (`app_core::effects::curve::sample`). */
export function sampleCurve(domain: CurveDomain, points: readonly ControlPoint[], x: number): number {
  if (points.length === 0) return domain === "tone" ? x : NO_CHANGE;
  const knots =
    domain === "hue"
      ? [-2, -1, 0, 1, 2].flatMap((turn) => points.map((p) => ({ x: p.x + turn, y: p.y })))
      : points;
  const next = knots.findIndex((p) => p.x > x);
  const b = knots[next];
  const a = knots[next - 1];
  if (!b) return knots.at(-1)?.y ?? NO_CHANGE;
  if (!a) return b.y;
  const h = b.x - a.x;
  const t = (x - a.x) / h;
  const u = 1 - t;
  const y =
    a.y * (1 + 2 * t) * u * u +
    b.y * (3 - 2 * t) * t * t +
    h * t * u * (slopeAt(knots, next - 1) * u - slopeAt(knots, next) * t);
  return clamp(y, Math.min(a.y, b.y), Math.max(a.y, b.y));
}

const PATH_STEPS = 96;

/** The curve as an SVG path in a `size` × `size` box, through every point. */
export function curvePath(domain: CurveDomain, points: readonly ControlPoint[], size: number): string {
  const xs = Array.from({ length: PATH_STEPS + 1 }, (_, i) => i / PATH_STEPS);
  return [...new Set([...xs, ...points.map((p) => p.x)])]
    .sort((a, b) => a - b)
    .map((x, i) => {
      const y = sampleCurve(domain, points, x);
      return `${i === 0 ? "M" : "L"} ${(x * size).toFixed(2)} ${((1 - y) * size).toFixed(2)}`;
    })
    .join(" ");
}
