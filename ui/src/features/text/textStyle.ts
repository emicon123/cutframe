/**
 * What the Text inspector sections show and send (design `text.md` §2, §3.1). Pure; Rust owns
 * the style, validates every value and keeps the ranges (`app-core/src/text.rs`). The limits here
 * only bound the sliders and typed values, like the other inspector sections.
 *
 * The scaled-number and colour helpers live with the other inspector conversions
 * (`transformValues.ts`); they are re-exported here because the title sections import them along
 * with the rest of the style rules.
 */
import type { TextStyle, TextStyleValue } from "@/bindings";

export {
  alphaOf,
  formatScaled,
  parseScaled,
  type Scaled,
  withAlpha,
} from "@/features/inspector/transformValues";

/** Bold in the UI is 700, regular 400 (`FontRef.weight`). */
export const BOLD_WEIGHT = 700;
export const REGULAR_WEIGHT = 400;
/** Weights from here up count as bold for the toggle. */
export const BOLD_FROM = 600;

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
  /** F2.15: −1 smile … 1 arch. */
  curve: [-1, 1],
} as const satisfies Record<string, readonly [number, number]>;

/** The size slider ends here (fraction of the canvas height); typed values go up to the range. */
export const SIZE_SLIDER_MAX = 0.3;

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
