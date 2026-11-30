/**
 * What the Text inspector sections show and send (design `text.md` §2, §3.1). Pure; Rust owns
 * the style, validates every value and keeps the ranges (`app-core/src/text.rs`). The limits here
 * only bound the sliders and typed values, like the other inspector sections.
 */
import type { Rgba8, TextStyle, TextStyleValue } from "@/bindings";
import { formatDecimal } from "@/features/inspector/transformValues";
import { clamp, parseNumber } from "@/features/inspector/values";

/** Bold in the UI is 700, regular 400 (`FontRef.weight`). */
export const BOLD_WEIGHT = 700;
export const REGULAR_WEIGHT = 400;
/** Weights from here up count as bold for the toggle. */
const BOLD_FROM = 600;

export const isBold = (style: TextStyle): boolean => style.font.weight >= BOLD_FROM;

/** The ranges of `TextStyle`'s numbers (Rust's `*_RANGE` constants), in model units. */
export const TEXT_RANGES = {
  size: [0.01, 1],
  letterSpacing: [-0.2, 1],
  lineSpacing: [0.5, 3],
  wrapWidth: [0.05, 2],
  angle: [-180, 180],
  strokeWidth: [0, 0.3],
  shadowLength: [0, 0.5],
  backgroundLength: [0, 1],
  glowRadius: [0.01, 1],
} as const satisfies Record<string, readonly [number, number]>;

/** The size slider ends here (fraction of the canvas height); typed values go up to the range. */
export const SIZE_SLIDER_MAX = 0.3;

/**
 * A model number shown scaled, e.g. a fraction of the canvas height as pixels or an em length as
 * percent of the font size: model × `scale`, `digits` decimals.
 */
export type Scaled = { scale: number; digits: number; range: readonly [number, number] };

export function formatScaled(value: number, { scale, digits }: Scaled): string {
  return formatDecimal(value * scale, digits);
}

/** Typed text → a model value clamped to the range; `null` when it is not a number. */
export function parseScaled(text: string, { scale, range }: Scaled): number | null {
  const shown = parseNumber(text);
  return shown === null ? null : clamp(shown / scale, range[0], range[1]);
}

// ── Colours ───────────────────────────────────────────────────────────────────────────────────

const HEX8 = /^#[0-9a-f]{8}$/i;

/** The alpha of `#rrggbbaa` as 0..=1 (opaque for anything else). */
export function alphaOf(color: Rgba8): number {
  return HEX8.test(color) ? parseInt(color.slice(7), 16) / 255 : 1;
}

/** `color` with its alpha set to `opacity` (0..=1, clamped). */
export function withAlpha(color: Rgba8, opacity: number): Rgba8 {
  const rgb = /^#[0-9a-f]{6}/i.test(color) ? color.slice(0, 7).toLowerCase() : "#000000";
  const alpha = Math.round(clamp(opacity, 0, 1) * 255);
  return `${rgb}${alpha.toString(16).padStart(2, "0")}`;
}

// ── Sub-styles ────────────────────────────────────────────────────────────────────────────────

/** The style keys that are set as a whole (`TextStyleValue` sub-style variants). */
export type SubStyleKey = "fill" | "stroke" | "shadow" | "background" | "glow";

type SubStyle<K extends SubStyleKey> = TextStyle[K];

/**
 * The value that sets field `field` of sub-style `key` to `value` on every clip: the primary
 * clip's whole sub-style with that field changed (design `text.md` §3.1), so every clip ends up
 * with the same sub-style.
 */
export function subStyleValue<K extends SubStyleKey, F extends keyof SubStyle<K>>(
  primary: TextStyle,
  key: K,
  field: F,
  value: SubStyle<K>[F],
): TextStyleValue {
  return { key, value: { ...primary[key], [field]: value } } as TextStyleValue;
}

/** The fill with its gradient's `field` changed (the gradient lives inside `fill`). */
export function gradientValue<F extends keyof TextStyle["fill"]["gradient"]>(
  primary: TextStyle,
  field: F,
  value: TextStyle["fill"]["gradient"][F],
): TextStyleValue {
  return { key: "fill", value: { ...primary.fill, gradient: { ...primary.fill.gradient, [field]: value } } };
}

/**
 * The primary clip of a multi-selection: the first selected one (selection order) among
 * `targets`, else the first target. Its sub-styles are the base of a sub-style edit.
 */
export function primaryOf<T extends { clip: { id: string } }>(
  targets: readonly T[],
  selection: readonly string[],
): T | undefined {
  for (const id of selection) {
    const target = targets.find((item) => item.clip.id === id);
    if (target) return target;
  }
  return targets[0];
}
