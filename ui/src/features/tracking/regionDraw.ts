/**
 * The box drawn on the preview for "Track object" (task 0766, design `region-tracking.md` §2.1,
 * §7): window points to a box in the clip's upright source picture. Pure.
 *
 * The engine publishes the clip's source-UV mapping (`PreviewLayout.region`): source UV `(u, v)`
 * is at `origin + u * uAxis + v * vAxis` in preview-window pixels, as for the mask handles, so
 * `uvAt` inverts it whatever the clip's position, scale, rotation, flip or crop.
 */
import type { PreviewRegion, RegionBox } from "@/bindings";
import { uvAt } from "@/features/compositing/mask";
import type { Point } from "@/features/preview/manipulate";

/** `PreviewLayout.region` with finite numbers only. */
export type ScreenRegion = { clip: string; origin: Point; u: Point; v: Point };

/** The smallest box side the tracker accepts, as a fraction of the source (2 %). */
export const MIN_BOX_SIDE = 0.02;

type MaybePoint = { x: number | null; y: number | null };

function finite(raw: MaybePoint): Point | null {
  const { x, y } = raw;
  return x !== null && y !== null && Number.isFinite(x) && Number.isFinite(y) ? { x, y } : null;
}

/** `PreviewLayout.region` as the UI uses it, or `null` when absent or not finite. */
export function normalizeRegion(raw: PreviewRegion | null | undefined): ScreenRegion | null {
  if (!raw) return null;
  const origin = finite(raw.origin);
  const u = finite(raw.uAxis);
  const v = finite(raw.vAxis);
  return origin && u && v ? { clip: raw.clip, origin, u, v } : null;
}

const clamp01 = (n: number) => Math.min(1, Math.max(0, n));

/**
 * The box spanned by a drag from `p0` to `p1` (window pixels), in source UV clamped to the
 * picture. With `square` the box is square in source pixels (`aspect` = source width / height),
 * grown from `p0` towards `p1` and shrunk to stay inside the picture. `null` when the mapping is
 * degenerate.
 */
export function boxFromDrag(
  region: ScreenRegion,
  p0: Point,
  p1: Point,
  square: boolean,
  aspect: number,
): RegionBox | null {
  const raw0 = uvAt(region, p0);
  const raw1 = uvAt(region, p1);
  if (!raw0 || !raw1) return null;
  const a = { x: clamp01(raw0.x), y: clamp01(raw0.y) };
  let b = { x: clamp01(raw1.x), y: clamp01(raw1.y) };
  if (square && aspect > 0 && Number.isFinite(aspect)) {
    const sx = b.x >= a.x ? 1 : -1;
    const sy = b.y >= a.y ? 1 : -1;
    // Side in source heights: the longer of the two drag extents.
    const room = Math.min((sx > 0 ? 1 - a.x : a.x) * aspect, sy > 0 ? 1 - a.y : a.y);
    const side = Math.min(Math.max(Math.abs(b.x - a.x) * aspect, Math.abs(b.y - a.y)), room);
    b = { x: a.x + (sx * side) / aspect, y: a.y + sy * side };
  }
  const left = Math.min(a.x, b.x);
  const top = Math.min(a.y, b.y);
  const width = Math.abs(b.x - a.x);
  const height = Math.abs(b.y - a.y);
  return { center: { x: left + width / 2, y: top + height / 2 }, size: { x: width, y: height } };
}

/** Whether the tracker accepts `box`: at least `MIN_BOX_SIDE` of the picture on each side. */
export function isBigEnough(box: RegionBox): boolean {
  return (box.size.x ?? 0) >= MIN_BOX_SIDE && (box.size.y ?? 0) >= MIN_BOX_SIDE;
}
