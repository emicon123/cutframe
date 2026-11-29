/**
 * Conversions for the Transform section and the canvas background (task 0350): position in canvas
 * pixels, scale in percent on a logarithmic slider, rotation in degrees, opacity in percent, crop
 * insets in percent with ratio presets, and `#rrggbbaa` colours. Pure; the model keeps fractions
 * of the canvas, scale factors, degrees and 0..=1 opacities (`VisualProps`).
 */
import {
  CLIP_SCALE_MAX,
  CLIP_SCALE_MIN,
  type ClipPropertyKey,
  type CropInsets,
  type FitMode,
  type Flip,
  type Rgba8,
  type Vec2,
  type VisualProps_Serialize,
} from "@/bindings";

import { clamp, parseNumber } from "./values";

/** A model float (`null` stands for a non-finite value in JSON) or `fallback`. */
export function num(value: number | null | undefined, fallback: number): number {
  return value ?? fallback;
}

/** `value` with at most `digits` decimals and no trailing zeros ("12.5", "100", never "-0"). */
export function formatDecimal(value: number, digits = 1): string {
  return String(Number(value.toFixed(digits)) + 0);
}

// ── Defaults and reset ────────────────────────────────────────────────────────────────────────

export const NO_CROP: CropInsets = { left: 0, top: 0, right: 0, bottom: 0 };

/** `VisualProps::default()`: centred, scale 1, rotation 0, opacity 1, no crop, no flip, `fit`. */
export const DEFAULT_VISUAL: VisualProps_Serialize = {
  position: { value: { x: 0, y: 0 } },
  scale: { value: { x: 1, y: 1 } },
  rotation: { value: 0 },
  opacity: { value: 1 },
  crop: { value: NO_CROP },
  flip: { horizontal: false, vertical: false },
  fit: "fit",
};

/** The visual keys the Transform section owns; "Reset all" resets these (not the audio ones). */
export const VISUAL_KEYS = [
  "position",
  "scale",
  "rotation",
  "opacity",
  "crop",
  "flip",
  "fit",
] as const satisfies readonly ClipPropertyKey[];

export type VisualKey = (typeof VISUAL_KEYS)[number];

const keyframed = (animated: { keyframes?: unknown[] }) => (animated.keyframes?.length ?? 0) > 0;

/**
 * Whether resetting `key` would change `visual`: it is off its default (`VisualProps::default()`:
 * centred, scale 1, rotation 0, opacity 1, no crop, no flip, `fit`) or has keyframes, which a
 * reset drops.
 */
export function isOffDefault(visual: VisualProps_Serialize, key: VisualKey): boolean {
  switch (key) {
    case "position": {
      const { x, y } = visual.position.value;
      return keyframed(visual.position) || num(x, 0) !== 0 || num(y, 0) !== 0;
    }
    case "scale": {
      const { x, y } = visual.scale.value;
      return keyframed(visual.scale) || num(x, 1) !== 1 || num(y, 1) !== 1;
    }
    case "rotation":
      return keyframed(visual.rotation) || num(visual.rotation.value, 0) !== 0;
    case "opacity":
      return keyframed(visual.opacity) || num(visual.opacity.value, 1) !== 1;
    case "crop":
      return keyframed(visual.crop) || !isUncropped(visual.crop.value);
    case "flip":
      return visual.flip.horizontal || visual.flip.vertical;
    case "fit":
      return visual.fit !== "fit";
  }
}

// ── Position ──────────────────────────────────────────────────────────────────────────────────

/** A position component (fraction of the canvas side) → canvas pixels. */
export function positionToPixels(fraction: number, side: number): number {
  return fraction * side;
}

/** Canvas pixels → a position component, the fraction of the canvas side `px` stands for. */
export function positionFromPixels(px: number, side: number): number {
  return side > 0 ? px / side : 0;
}

/** The position field's text: canvas pixels with one decimal at most. */
export function formatPosition(fraction: number, side: number): string {
  return formatDecimal(positionToPixels(fraction, side));
}

export function parsePosition(text: string, side: number): number | null {
  const px = parseNumber(text);
  return px === null ? null : positionFromPixels(px, side);
}

// ── Scale ─────────────────────────────────────────────────────────────────────────────────────

/**
 * Typed percent → a scale factor: the magnitude clamped to `CLIP_SCALE_MIN ..= CLIP_SCALE_MAX`
 * (1 % ..= 10 000 %), the sign kept (negative mirrors). 0 % becomes the minimum.
 */
export function scaleFromPercent(percent: number): number {
  const magnitude = clamp(Math.abs(percent) / 100, CLIP_SCALE_MIN, CLIP_SCALE_MAX);
  return percent < 0 ? -magnitude : magnitude;
}

/** The scale field's text: signed percent with one decimal at most ("100", "-50", "12.5"). */
export function formatScale(scale: number): string {
  return formatDecimal(scale * 100);
}

export function parseScale(text: string): number | null {
  const percent = parseNumber(text);
  return percent === null ? null : scaleFromPercent(percent);
}

/** The scale slider runs 0 ..= `SCALE_SLIDER_MAX`, logarithmic in the magnitude, 1 % to 10 000 %. */
export const SCALE_SLIDER_MAX = 1000;
/** A dragged position within this many steps of 100 % snaps to 100 % (the detent). */
export const SCALE_DETENT = 6;
const SCALE_RANGE = Math.log(CLIP_SCALE_MAX / CLIP_SCALE_MIN);

export function scaleToSlider(scale: number): number {
  const magnitude = clamp(Math.abs(scale), CLIP_SCALE_MIN, CLIP_SCALE_MAX);
  return Math.round((Math.log(magnitude / CLIP_SCALE_MIN) / SCALE_RANGE) * SCALE_SLIDER_MAX);
}

/** A slider position → a scale magnitude (always positive), with the detent at 100 %. */
export function sliderToScale(position: number): number {
  const at = clamp(position, 0, SCALE_SLIDER_MAX);
  if (Math.abs(at - scaleToSlider(1)) <= SCALE_DETENT) return 1;
  const magnitude = CLIP_SCALE_MIN * Math.exp((at / SCALE_SLIDER_MAX) * SCALE_RANGE);
  // Two decimals of a percent: the field shows what was sent.
  return clamp(Math.round(magnitude * 10_000) / 10_000, CLIP_SCALE_MIN, CLIP_SCALE_MAX);
}

/** `magnitude` with the sign of `like` (a dragged magnitude keeps the axis mirrored or not). */
export function withSignOf(magnitude: number, like: number): number {
  return like < 0 ? -Math.abs(magnitude) : Math.abs(magnitude);
}

/** A scale magnitude clamped into the model's range, sign kept. */
function clampScale(scale: number): number {
  return withSignOf(clamp(Math.abs(scale), CLIP_SCALE_MIN, CLIP_SCALE_MAX), scale);
}

/**
 * The scale to send when one value is set on `axis` of `current`. Unlocked, the other axis keeps
 * its value. With the aspect lock, the other axis keeps its ratio to this one (so a uniform scale
 * stays uniform and a mirrored axis stays mirrored), clamped into the model's range.
 */
export function scaleWith(current: Vec2, axis: "x" | "y", value: number, locked: boolean): Vec2 {
  const x = num(current.x, 1);
  const y = num(current.y, 1);
  const next = clampScale(value);
  if (axis === "x") return { x: next, y: locked ? clampScale(next * (y / x)) : y };
  return { x: locked ? clampScale(next * (x / y)) : x, y: next };
}

// ── Rotation and opacity ──────────────────────────────────────────────────────────────────────

/** The rotation slider's range in degrees; the number field takes any angle. */
export const ROTATION_SLIDER_LIMIT = 360;

/**
 * The rotation after "Rotate 90°": 90° clockwise more, wrapped by whole turns into the slider's
 * range when it passes 360° (450° and 90° look the same; the model keeps any angle).
 */
export function rotate90(rotation: number): number {
  const next = rotation + 90;
  if (next <= ROTATION_SLIDER_LIMIT) return next;
  return next - 360 * Math.ceil((next - ROTATION_SLIDER_LIMIT) / 360);
}

export function formatRotation(degrees: number): string {
  return formatDecimal(degrees);
}

export const parseRotation = parseNumber;

/** Typed or dragged percent → opacity, clamped to 0 ..= 1. */
export function opacityFromPercent(percent: number): number {
  return clamp(percent, 0, 100) / 100;
}

export function formatOpacity(opacity: number): string {
  return formatDecimal(opacity * 100);
}

export function parseOpacity(text: string): number | null {
  const percent = parseNumber(text);
  return percent === null ? null : opacityFromPercent(percent);
}

// ── Flip and fit ──────────────────────────────────────────────────────────────────────────────

export const FIT_MODES: readonly FitMode[] = ["fit", "fill", "stretch"];

/** `flip` with one axis toggled to `on`. */
export function flipWith(flip: Flip, axis: keyof Flip, on: boolean): Flip {
  return { ...flip, [axis]: on };
}

// ── Crop ──────────────────────────────────────────────────────────────────────────────────────

export type CropSide = keyof CropInsets;

export const CROP_SIDES: readonly CropSide[] = ["left", "top", "right", "bottom"];

const OPPOSITE: Record<CropSide, CropSide> = { left: "right", right: "left", top: "bottom", bottom: "top" };

/** The smallest part of the source a crop leaves visible on each axis (1 %). */
export const MIN_CROP_VISIBLE = 0.01;

const inset = (crop: CropInsets, side: CropSide) => num(crop[side], 0);

export function isUncropped(crop: CropInsets): boolean {
  return CROP_SIDES.every((side) => inset(crop, side) === 0);
}

/** The model's rule: each inset >= 0, left + right < 1, top + bottom < 1. */
export function isValidCrop(crop: CropInsets): boolean {
  return (
    CROP_SIDES.every((side) => inset(crop, side) >= 0) &&
    inset(crop, "left") + inset(crop, "right") < 1 &&
    inset(crop, "top") + inset(crop, "bottom") < 1
  );
}

/**
 * `crop` with one inset set from a typed percent, clamped to `0 ..= 1 − opposite − 1 %` so the
 * result stays valid and at least 1 % of the source shows.
 */
export function cropWith(crop: CropInsets, side: CropSide, percent: number): CropInsets {
  const limit = Math.max(0, 1 - inset(crop, OPPOSITE[side]) - MIN_CROP_VISIBLE);
  return { ...crop, [side]: clamp(percent / 100, 0, limit) };
}

export function formatCropInset(fraction: number): string {
  return formatDecimal(fraction * 100);
}

export type CropPreset = { id: "free" | "16:9" | "9:16" | "1:1" | "4:3"; ratio: number | null };

/** Fixed-ratio crops (width / height of the visible part); `free` is the whole source. */
export const CROP_PRESETS: readonly CropPreset[] = [
  { id: "free", ratio: null },
  { id: "16:9", ratio: 16 / 9 },
  { id: "9:16", ratio: 9 / 16 },
  { id: "1:1", ratio: 1 },
  { id: "4:3", ratio: 4 / 3 },
];

/**
 * The centred crop of a `width × height` (display-oriented) source whose visible part has the
 * aspect `ratio`: a wider source loses equal strips left and right, a taller one top and bottom.
 * `null` (Free) is no crop.
 */
export function cropForRatio(ratio: number | null, width: number, height: number): CropInsets {
  if (ratio === null || !(width > 0) || !(height > 0)) return NO_CROP;
  const aspect = width / height;
  if (aspect > ratio) {
    const side = (1 - ratio / aspect) / 2;
    return { left: side, top: 0, right: side, bottom: 0 };
  }
  const side = (1 - aspect / ratio) / 2;
  return { left: 0, top: side, right: 0, bottom: side };
}

/** Aspects closer than this (relative) count as the same ratio. */
const RATIO_TOLERANCE = 0.005;

export function sameRatio(a: number, b: number): boolean {
  return Math.abs(a - b) <= RATIO_TOLERANCE * Math.max(a, b);
}

/**
 * The preset `crop` matches on a `width × height` source: `free` when nothing is cut, a fixed
 * ratio when the visible part has its aspect and is centred, otherwise `null` (a free crop).
 */
export function activeCropPreset(crop: CropInsets, width: number, height: number): CropPreset["id"] | null {
  if (isUncropped(crop)) return "free";
  const match = CROP_PRESETS.find((preset) => {
    if (preset.ratio === null) return false;
    const expected = cropForRatio(preset.ratio, width, height);
    return CROP_SIDES.every((side) => Math.abs(inset(crop, side) - num(expected[side], 0)) < 1e-4);
  });
  return match?.id ?? null;
}

// ── Canvas background colour ──────────────────────────────────────────────────────────────────

/** `#rrggbbaa` → the `#rrggbb` a native colour input takes. */
export function colorToInput(color: Rgba8): string {
  return /^#[0-9a-f]{6}/i.test(color) ? color.slice(0, 7).toLowerCase() : "#000000";
}

/** A native colour input's `#rrggbb` → `#rrggbbaa`, keeping the alpha of `current`. */
export function colorFromInput(hex: string, current: Rgba8): Rgba8 {
  const alpha = /^#[0-9a-f]{8}$/i.test(current) ? current.slice(7) : "ff";
  return `${hex.slice(0, 7)}${alpha}`.toLowerCase();
}

/**
 * A typed colour: `#rgb`, `#rrggbb` or `#rrggbbaa`, with or without `#`, any case → lowercase
 * `#rrggbbaa` (opaque unless an alpha is typed). `null` when it is not one.
 */
export function parseColor(text: string): Rgba8 | null {
  const hex = text.trim().replace(/^#/, "").toLowerCase();
  if (!/^[0-9a-f]+$/.test(hex)) return null;
  if (hex.length === 3) return `#${hex.replace(/./g, "$&$&")}ff`;
  if (hex.length === 6) return `#${hex}ff`;
  if (hex.length === 8) return `#${hex}`;
  return null;
}

/** The colour field's text: `#rrggbb`, with the alpha only when it is not opaque. */
export function formatColor(color: Rgba8): string {
  const lower = color.toLowerCase();
  return lower.endsWith("ff") && lower.length === 9 ? lower.slice(0, 7) : lower;
}

/** The blur slider in percent of the strongest blur. */
export function blurFromPercent(percent: number): number {
  return clamp(percent, 0, 100) / 100;
}

export function formatBlur(amount: number): string {
  return formatDecimal(amount * 100, 0);
}

export function parseBlur(text: string): number | null {
  const percent = parseNumber(text);
  return percent === null ? null : blurFromPercent(percent);
}

/** The blur a background switched to Blur starts with. */
export const DEFAULT_BLUR = 0.5;
/** The colour a background switched to Colour starts with. */
export const DEFAULT_BACKGROUND_COLOR: Rgba8 = "#000000ff";
