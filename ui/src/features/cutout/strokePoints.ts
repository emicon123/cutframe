/**
 * The brush of an object cutout (task 0930, design `local-cutout.md` §7): a painted line in the
 * clip's upright source picture to the few points Rust stores as marks. Pure.
 */
import type { Point } from "@/features/preview/manipulate";

/** The most points `addCutoutMarks` takes for one stroke. */
export const MAX_STROKE_MARKS = 8;
/** The most points of an unfinished stroke the engine draws. */
export const MAX_STROKE_POINTS = 1024;
/** Marks closer than this (a part of the picture) say nothing new and use up the clip's marks. */
const MIN_SPACING = 0.02;

/** `points` with `next`; a very long stroke is thinned out, so it never ends early. */
export function extendStroke(points: readonly Point[], next: Point): Point[] {
  const kept = points.length < MAX_STROKE_POINTS ? points : points.filter((_, i) => i % 2 === 0);
  return [...kept, next];
}

const insidePicture = ({ x, y }: Point) => x >= 0 && x <= 1 && y >= 0 && y <= 1;

/**
 * The marks of a stroke: at most `max` points evenly along it, both ends included, fewer for a
 * short one and one for a click. What was painted beside the picture does not count; empty when
 * that is everything.
 */
export function strokePoints(stroke: readonly Point[], max = MAX_STROKE_MARKS): Point[] {
  const points = stroke.filter(insidePicture);
  const [first] = points;
  if (!first) return [];
  /** The pieces of the stroke, each with the length before it. */
  const pieces: { a: Point; b: Point; from: number; length: number }[] = [];
  let total = 0;
  let a = first;
  for (const b of points.slice(1)) {
    const length = Math.hypot(b.x - a.x, b.y - a.y);
    if (length > 0) pieces.push({ a, b, from: total, length });
    total += length;
    a = b;
  }
  const count = Math.min(max, 1 + Math.floor(total / MIN_SPACING));
  if (count < 2) return [first];
  return Array.from({ length: count }, (_, n) => {
    const at = (total * n) / (count - 1);
    const piece = pieces.find(({ from, length }) => at <= from + length) ?? pieces.at(-1);
    if (!piece) return first;
    const part = Math.min(1, (at - piece.from) / piece.length);
    return {
      x: piece.a.x + (piece.b.x - piece.a.x) * part,
      y: piece.a.y + (piece.b.y - piece.a.y) * part,
    };
  });
}
