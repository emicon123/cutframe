/**
 * The CSS approximation of a `TextStyle` for the Library's style tiles (design
 * `text-advanced.md` §6.3): fill or gradient, stroke, shadow and glow, background box, weight,
 * italic, case, letter spacing and the family (falling back to `sans-serif` where the WebView
 * does not have it). The library is DOM, not the preview, so close is good enough. Lengths in em
 * stay em, so the sample scales with its font size.
 */
import type { CSSProperties } from "react";

import type { TextCase, TextStyle } from "@/bindings";

const CASES: Record<TextCase, CSSProperties["textTransform"]> = {
  asTyped: "none",
  upper: "uppercase",
  lower: "lowercase",
  title: "capitalize",
};

const em = (value: number | null, fallback = 0) => `${value ?? fallback}em`;

/** The box behind the sample: the style's background, when it has one. */
export function sampleBoxCss(style: TextStyle): CSSProperties {
  const { background } = style;
  if (!background.enabled) return {};
  return {
    backgroundColor: background.color,
    padding: `${em((background.padding ?? 0) * 0.5)} ${em(background.padding)}`,
    borderRadius: em(background.cornerRadius),
  };
}

/** The glyphs of the sample: font, fill, stroke, shadow and glow. */
export function sampleTextCss(style: TextStyle): CSSProperties {
  const { font, fill, stroke, shadow, glow } = style;
  const shadows: string[] = [];
  if (shadow.enabled) {
    const angle = ((shadow.angle ?? 0) * Math.PI) / 180;
    const distance = shadow.distance ?? 0;
    const dx = (Math.cos(angle) * distance).toFixed(3);
    const dy = (Math.sin(angle) * distance).toFixed(3);
    shadows.push(`${dx}em ${dy}em ${em(shadow.blur)} ${shadow.color}`);
  }
  if (glow.enabled) shadows.push(`0 0 ${em(glow.radius)} ${glow.color}`);
  const css: CSSProperties = {
    fontFamily: `"${font.family}", sans-serif`,
    fontWeight: font.weight,
    fontStyle: font.italic ? "italic" : "normal",
    textTransform: CASES[style.case],
    letterSpacing: em(style.letterSpacing),
    textDecoration: style.underline ? "underline" : "none",
    color: fill.color,
    textShadow: shadows.length > 0 ? shadows.join(", ") : undefined,
    WebkitTextStroke: stroke.enabled ? `${em(stroke.width)} ${stroke.color}` : undefined,
    paintOrder: "stroke fill",
  };
  if (fill.gradient.enabled) {
    // The model's 0° runs left to right, CSS's 0° bottom to top.
    css.backgroundImage = `linear-gradient(${(fill.gradient.angle ?? 0) + 90}deg, ${fill.color}, ${fill.gradient.to})`;
    css.backgroundClip = "text";
    css.WebkitBackgroundClip = "text";
    css.color = "transparent";
  }
  return css;
}
