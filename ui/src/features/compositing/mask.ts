/**
 * Masks and chroma key in the UI (F2.64-F2.66, design `compositing.md` §2-§5): which instance of
 * a clip is its mask or its chroma key, which parameters a mask shape uses, and the drag math of
 * the mask handles the engine publishes (`PreviewLayout.mask`). Pure; Rust owns the model and
 * evaluates keyframes.
 *
 * Mask geometry: the mask's centre is a source UV (0..1 over the upright source), its sizes are in
 * source heights, and its rotation turns its frame clockwise (y down). On screen a source UV
 * `(u, v)` is at `origin + u * uAxis + v * vAxis` (window pixels), so every handle position maps
 * back to the mask's values without rebuilding the clip's transform.
 */
import type { EffectInstanceView_Serialize, ParamValue, PreviewMask } from "@/bindings";

import type { Point } from "@/features/preview/manipulate";

/** The mask package (`effects/mask`), at most one per clip. */
export const MASK_ID = "mask";
/** The chroma key package (`effects/chroma-key`), at most one per clip. */
export const CHROMA_KEY_ID = "chroma-key";

export const MASK_SHAPES = ["linear", "mirror", "circle", "rectangle", "heart", "star"] as const;
export type MaskShape = (typeof MASK_SHAPES)[number];

/** The mask's slider parameters. */
export type MaskSlider = "width" | "height" | "rotation" | "roundness" | "feather";

/** The sliders a shape uses, in display order (a linear mask has no size, only a mirror's band). */
export function maskSliders(shape: MaskShape): MaskSlider[] {
  switch (shape) {
    case "linear":
      return ["rotation", "feather"];
    case "mirror":
      return ["height", "rotation", "feather"];
    case "rectangle":
      return ["width", "height", "rotation", "roundness", "feather"];
    default:
      return ["width", "height", "rotation", "feather"];
  }
}

/** The clip's instance of the package `effect`, or `null`. */
export function instanceOf(
  clip: { effects: readonly EffectInstanceView_Serialize[] },
  effect: string,
): EffectInstanceView_Serialize | null {
  return clip.effects.find((instance) => instance.effect.id === effect) ?? null;
}

const isShape = (value: unknown): value is MaskShape =>
  typeof value === "string" && (MASK_SHAPES as readonly string[]).includes(value);

/** The shape of a mask instance (the manifest default, circle, when not stored). */
export function maskShape(instance: EffectInstanceView_Serialize): MaskShape {
  const value = instance.params.shape?.value;
  return isShape(value) ? value : "circle";
}

/** A mask instance's stored `invert` (default off). */
export function maskInverted(instance: EffectInstanceView_Serialize): boolean {
  return instance.params.invert?.value === true;
}

/** The stored static value of a parameter, or `fallback`. */
export function staticParam<T extends ParamValue>(
  instance: EffectInstanceView_Serialize | null,
  param: string,
  fallback: T,
): T | ParamValue {
  return instance?.params[param]?.value ?? fallback;
}

// ── Handles ─────────────────────────────────────────────────────────────────────────────────────

/** The mask handles with finite numbers only. */
export type ScreenMask = {
  clip: string;
  instance: string;
  origin: Point;
  u: Point;
  v: Point;
  aspect: number;
  center: Point;
  width: Point | null;
  height: Point | null;
  rotate: Point;
};

type MaybePoint = { x: number | null; y: number | null };

function finite(raw: MaybePoint | null | undefined): Point | null {
  if (!raw) return null;
  const { x, y } = raw;
  return x !== null && y !== null && Number.isFinite(x) && Number.isFinite(y) ? { x, y } : null;
}

/** `PreviewLayout.mask` as the UI uses it, or `null` when absent or not finite. */
export function normalizeMask(raw: PreviewMask | null | undefined): ScreenMask | null {
  if (!raw) return null;
  const origin = finite(raw.origin);
  const u = finite(raw.uAxis);
  const v = finite(raw.vAxis);
  const center = finite(raw.center);
  const rotate = finite(raw.rotate);
  const aspect = raw.aspect;
  if (!origin || !u || !v || !center || !rotate || aspect === null || !(aspect > 0)) return null;
  return {
    clip: raw.clip,
    instance: raw.instance,
    origin,
    u,
    v,
    aspect,
    center,
    width: finite(raw.width),
    height: finite(raw.height),
    rotate,
  };
}

/** The source UV at window point `w`, or `null` when the axes are degenerate. */
export function uvAt(mask: Pick<ScreenMask, "origin" | "u" | "v">, w: Point): Point | null {
  const { u, v } = mask;
  const det = u.x * v.y - v.x * u.y;
  if (Math.abs(det) < 1e-9) return null;
  const dx = w.x - mask.origin.x;
  const dy = w.y - mask.origin.y;
  return { x: (dx * v.y - v.x * dy) / det, y: (u.x * dy - dx * u.y) / det };
}

/** `w` relative to the mask centre in source heights, before the mask's rotation. */
function fromCenter(mask: ScreenMask, w: Point): Point | null {
  const uv = uvAt(mask, w);
  const c = uvAt(mask, mask.center);
  if (!uv || !c) return null;
  return { x: (uv.x - c.x) * mask.aspect, y: uv.y - c.y };
}

const degrees = (p: Point) => (Math.atan2(p.y, p.x) * 180) / Math.PI;

/** The mask's rotation as the handles show it (the rotation handle is straight above the centre). */
export function maskRotation(mask: ScreenMask): number {
  const p = fromCenter(mask, mask.rotate);
  return p ? wrapDegrees(degrees(p) + 90) : 0;
}

/** Into -180..180. */
function wrapDegrees(angle: number): number {
  const wrapped = ((((angle + 180) % 360) + 360) % 360) - 180;
  return Object.is(wrapped, -0) ? 0 : wrapped;
}

/** The parameter limits of the mask package (`effects/mask/effect.json`). */
export const MASK_SIZE_MIN = 0.01;
export const MASK_SIZE_MAX = 4;

const clampSize = (size: number) => Math.min(MASK_SIZE_MAX, Math.max(MASK_SIZE_MIN, size));

/** A centre drag from `p0` to `p`: the new centre UV (the grabbed point stays under the pointer). */
export function movedMaskCenter(mask: ScreenMask, p0: Point, p: Point): Point | null {
  const c = uvAt(mask, mask.center);
  const a = uvAt(mask, p0);
  const b = uvAt(mask, p);
  if (!c || !a || !b) return null;
  return { x: c.x + b.x - a.x, y: c.y + b.y - a.y };
}

/**
 * A width or height handle at `p`: twice the pointer's distance from the centre along the mask's
 * own axis, in source heights, clamped to the package range.
 */
export function maskSizeAt(mask: ScreenMask, axis: "width" | "height", p: Point): number | null {
  const d = fromCenter(mask, p);
  if (!d) return null;
  const a = (maskRotation(mask) * Math.PI) / 180;
  const along =
    axis === "width" ? d.x * Math.cos(a) + d.y * Math.sin(a) : -d.x * Math.sin(a) + d.y * Math.cos(a);
  return clampSize(2 * Math.abs(along));
}

/**
 * A rotation drag from `p0` to `p` around the centre, starting at `start` degrees: Shift snaps to
 * 15° steps. The result stays in the package range -360..360.
 */
export function rotatedMask(
  mask: ScreenMask,
  start: number,
  p0: Point,
  p: Point,
  snap: boolean,
): number | null {
  const a = fromCenter(mask, p0);
  const b = fromCenter(mask, p);
  if (!a || !b) return null;
  let angle = start + wrapDegrees(degrees(b) - degrees(a));
  if (snap) angle = Math.round(angle / 15) * 15;
  if (angle > 360) angle -= 360;
  if (angle < -360) angle += 360;
  return angle;
}

/** The mask handle under `p` within `radius` window pixels (the rotation handle first). */
export type MaskHandle = "rotate" | "width" | "height" | "center";

export function hitMaskHandle(mask: ScreenMask, p: Point, radius: number): MaskHandle | null {
  const near = (q: Point | null) => q !== null && Math.hypot(p.x - q.x, p.y - q.y) <= radius;
  if (near(mask.rotate)) return "rotate";
  if (near(mask.width)) return "width";
  if (near(mask.height)) return "height";
  if (near(mask.center)) return "center";
  return null;
}
