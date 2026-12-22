/**
 * Editing a speed curve (design `compound-group-speed-curves.md` §3) as pure functions on its
 * points: `x` is a position in the clip (0 ..= 10,000, start to end), `speed` a percent, linear
 * between points. Rust owns the retiming; these keep what the UI sends inside `setSpeedCurve`'s
 * limits and shape the graph, whose speed axis is logarithmic with 1× in the middle.
 */
import type { ClipView_Serialize, CurvePoint, Speed, Time } from "@/bindings";
import { MAX_SPEED, MIN_SPEED, NORMAL_SPEED } from "@/features/timeline/retime";

import { clamp } from "./values";

/** `x` at the clip's end. */
export const CURVE_FULL = 10_000;
/** The smallest step of `x` between neighbours (1 % of the clip). */
export const CURVE_MIN_STEP = 100;
export const CURVE_MAX_POINTS = 16;
export const CURVE_MIN_SPEED: Speed = 10;
export const CURVE_MAX_SPEED: Speed = 1000;
/** A dragged point this close to 1× (as a fraction of the axis) snaps to it. */
const NORMAL_DETENT = 0.02;
/** Arrow-key steps: 1 % of the clip and 1/50 of the speed axis; a tenth of them with Shift. */
const KEY_STEP_X = 100;
const KEY_STEP_SPEED = 0.02;

const SPEED_RATIO = Math.log(CURVE_MAX_SPEED / CURVE_MIN_SPEED);

/** A speed's height on the graph: 0 (0.1×, bottom) ..= 1 (10×, top), 1× at 0.5. */
export function speedToLevel(speed: number): number {
  return Math.log(clamp(speed, CURVE_MIN_SPEED, CURVE_MAX_SPEED) / CURVE_MIN_SPEED) / SPEED_RATIO;
}

export function levelToSpeed(level: number): Speed {
  const speed = Math.round(CURVE_MIN_SPEED * Math.exp(clamp(level, 0, 1) * SPEED_RATIO));
  return clamp(speed, CURVE_MIN_SPEED, CURVE_MAX_SPEED);
}

/** `levelToSpeed` with a detent at 1×, for the pointer. */
export function draggedSpeed(level: number): Speed {
  return Math.abs(level - speedToLevel(NORMAL_SPEED)) <= NORMAL_DETENT ? NORMAL_SPEED : levelToSpeed(level);
}

/** The curve a clip at a constant speed starts from. */
export function flatCurve(speed: Speed): CurvePoint[] {
  const level = clamp(speed, CURVE_MIN_SPEED, CURVE_MAX_SPEED);
  return [
    { x: 0, speed: level },
    { x: CURVE_FULL, speed: level },
  ];
}

export function sameCurve(a: readonly CurvePoint[], b: readonly CurvePoint[]): boolean {
  return a.length === b.length && a.every((p, i) => p.x === b[i]?.x && p.speed === b[i].speed);
}

/** The speed of the curve at `x`. */
export function curveSpeedAt(points: readonly CurvePoint[], x: number): number {
  const next = points.findIndex((p) => p.x >= x);
  const b = points[next];
  const a = points[next - 1];
  if (!b) return points.at(-1)?.speed ?? NORMAL_SPEED;
  if (!a) return b.speed;
  return a.speed + ((b.speed - a.speed) * (x - a.x)) / (b.x - a.x);
}

/** The two end points stay at the clip's edges: they only change speed and cannot be removed. */
export function isEndPoint(points: readonly CurvePoint[], index: number): boolean {
  return index <= 0 || index >= points.length - 1;
}

/** `points` with point `index` at (`x`, `speed`), kept between its neighbours and in range. */
export function movePoint(
  points: readonly CurvePoint[],
  index: number,
  x: number,
  speed: number,
): CurvePoint[] {
  return points.map((point, i) => {
    if (i !== index) return point;
    const before = points[index - 1];
    const after = points[index + 1];
    return {
      x:
        before && after ? clamp(Math.round(x), before.x + CURVE_MIN_STEP, after.x - CURVE_MIN_STEP) : point.x,
      speed: clamp(Math.round(speed), CURVE_MIN_SPEED, CURVE_MAX_SPEED),
    };
  });
}

/**
 * `points` with a new one near `x` (moved into the room between its neighbours) at `speed`, or on
 * the curve without one, and its index. `null` when the curve is full or has no room there.
 */
export function insertPoint(
  points: readonly CurvePoint[],
  x: number,
  speed?: Speed,
): { points: CurvePoint[]; index: number } | null {
  if (points.length >= CURVE_MAX_POINTS) return null;
  const at = clamp(Math.round(x), 0, CURVE_FULL);
  const index = Math.max(
    1,
    points.findIndex((p) => p.x >= at),
  );
  const before = points[index - 1];
  const after = points[index];
  if (!before || !after || after.x - before.x < 2 * CURVE_MIN_STEP) return null;
  const placed = clamp(at, before.x + CURVE_MIN_STEP, after.x - CURVE_MIN_STEP);
  const point = { x: placed, speed: speed ?? Math.round(curveSpeedAt(points, placed)) };
  return { points: [...points.slice(0, index), point, ...points.slice(index)], index };
}

/** The middle of the widest gap between points: where a point goes when `x` has no room. */
export function widestGap(points: readonly CurvePoint[]): number {
  let widest = 0;
  let middle = CURVE_FULL / 2;
  points.forEach((point, i) => {
    const gap = point.x - (points[i - 1]?.x ?? point.x);
    if (gap <= widest) return;
    widest = gap;
    middle = point.x - gap / 2;
  });
  return middle;
}

/** `points` without point `index`; `null` for the end points. */
export function removePoint(points: readonly CurvePoint[], index: number): CurvePoint[] | null {
  return isEndPoint(points, index) ? null : points.filter((_, i) => i !== index);
}

/**
 * `points` after `key` on point `index`: Left / Right move it in time, Up / Down change its speed
 * (stopping at 1× on the way), Home / End set the lowest and highest speed; `fine` (Shift) makes a
 * step ten times smaller. `null` for other keys.
 */
export function nudgePoint(
  points: readonly CurvePoint[],
  index: number,
  key: string,
  fine: boolean,
): CurvePoint[] | null {
  const point = points[index];
  if (!point) return null;
  const scale = fine ? 0.1 : 1;
  switch (key) {
    case "ArrowLeft":
      return movePoint(points, index, point.x - KEY_STEP_X * scale, point.speed);
    case "ArrowRight":
      return movePoint(points, index, point.x + KEY_STEP_X * scale, point.speed);
    case "ArrowUp":
    case "ArrowDown": {
      const direction = key === "ArrowUp" ? 1 : -1;
      const stepped = levelToSpeed(speedToLevel(point.speed) + direction * KEY_STEP_SPEED * scale);
      // Rounding must not hold a slow point in place.
      const speed = stepped === point.speed ? point.speed + direction : stepped;
      const crosses = (point.speed - NORMAL_SPEED) * (speed - NORMAL_SPEED) < 0;
      return movePoint(points, index, point.x, crosses ? NORMAL_SPEED : speed);
    }
    case "Home":
      return movePoint(points, index, point.x, CURVE_MIN_SPEED);
    case "End":
      return movePoint(points, index, point.x, CURVE_MAX_SPEED);
    default:
      return null;
  }
}

/** Lines drawn per segment: the speed is linear between points, so it bends on the log axis. */
const PATH_STEPS = 12;

/** The curve as an SVG path in a `width` × `height` box. */
export function speedCurvePath(points: readonly CurvePoint[], width: number, height: number): string {
  const at = (x: number, speed: number) =>
    `${((x / CURVE_FULL) * width).toFixed(2)} ${((1 - speedToLevel(speed)) * height).toFixed(2)}`;
  const [first] = points;
  if (!first) return "";
  let path = `M ${at(first.x, first.speed)}`;
  points.forEach((b, i) => {
    const a = points[i - 1];
    if (!a) return;
    const steps = a.speed === b.speed ? 1 : PATH_STEPS;
    for (let s = 1; s <= steps; s += 1) {
      const f = s / steps;
      path += ` L ${at(a.x + (b.x - a.x) * f, a.speed + (b.speed - a.speed) * f)}`;
    }
  });
  return path;
}

/** Where timeline time `time` falls in the clip, as a fraction; `null` outside it. */
export function clipFraction(clip: { start: Time; duration: Time }, time: number): number | null {
  const offset = time - clip.start;
  return clip.duration > 0 && offset >= 0 && offset < clip.duration ? offset / clip.duration : null;
}

/** The constant speed that plays a clip's used source in the time it takes now. */
export function averageSpeed(clip: Pick<ClipView_Serialize, "source" | "sourceEnd" | "duration">): Speed {
  const { source } = clip;
  if (source.kind !== "media" && source.kind !== "compound") return NORMAL_SPEED;
  if (clip.sourceEnd == null || clip.duration <= 0) return NORMAL_SPEED;
  const percent = ((clip.sourceEnd - source.sourceIn) * 100) / clip.duration;
  return clamp(Math.round(percent), MIN_SPEED, MAX_SPEED);
}
