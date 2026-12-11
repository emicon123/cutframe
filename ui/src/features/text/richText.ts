/**
 * What the docked editor's rich-text toolbar reads (F2.14, design `text-advanced.md` §6.1). Pure:
 * converts the textarea's UTF-16 selection into the UTF-8 byte range Rust's spans use, and reads
 * the stored spans for the buttons' pressed state. No span arithmetic beyond reading: every change
 * is a `setTextSpanStyle` command and Rust owns the result.
 */
import type { SpanStyle, SpanStyleValue_Deserialize, TextSpan, TextStyle } from "@/bindings";

import { BOLD_FROM, BOLD_WEIGHT, isBold, REGULAR_WEIGHT } from "./textStyle";

const encoder = new TextEncoder();

/** The UTF-8 byte offset of UTF-16 offset `offset` in `content`. */
export function utf16ToUtf8(content: string, offset: number): number {
  return encoder.encode(content.slice(0, Math.max(0, Math.min(offset, content.length)))).length;
}

/** A byte range of the typed content: `start < end`, on char boundaries. */
export type ByteRange = { start: number; end: number };

/** The textarea selection as a byte range; `null` when it is empty. */
export function selectionRange(content: string, selStart: number, selEnd: number): ByteRange | null {
  const from = Math.min(selStart, selEnd);
  const to = Math.max(selStart, selEnd);
  if (from === to) return null;
  return { start: utf16ToUtf8(content, from), end: utf16ToUtf8(content, to) };
}

export type FormatState = "on" | "off" | "mixed";

/** The toggles of the toolbar: each one's value on a glyph, from its span or the clip style. */
export type ToggleKey = "bold" | "italic" | "underline";

const spanValue: Record<ToggleKey, (style: SpanStyle) => boolean | undefined> = {
  bold: (style) => (style.weight == null ? undefined : style.weight >= BOLD_FROM),
  italic: (style) => style.italic ?? undefined,
  underline: (style) => style.underline ?? undefined,
};

const baseValue: Record<ToggleKey, (style: TextStyle) => boolean> = {
  bold: isBold,
  italic: (style) => style.font.italic,
  underline: (style) => style.underline,
};

/**
 * The pieces of `range`: each stored span's part inside it, and the gaps between them (`style`
 * `null`, i.e. the clip's style).
 */
function piecesIn(spans: readonly TextSpan[], range: ByteRange): (SpanStyle | null)[] {
  const pieces: (SpanStyle | null)[] = [];
  let at = range.start;
  for (const span of spans) {
    if (span.end <= at) continue;
    if (span.start >= range.end) break;
    if (span.start > at) pieces.push(null);
    pieces.push(span.style);
    at = span.end;
    if (at >= range.end) break;
  }
  if (at < range.end) pieces.push(null);
  return pieces;
}

/** Whether `key` is on for every glyph of `range`, for none, or for some. */
export function spanStateIn(
  spans: readonly TextSpan[],
  range: ByteRange,
  key: ToggleKey,
  base: TextStyle,
): FormatState {
  const values = new Set(
    piecesIn(spans, range).map(
      (style) => (style ? spanValue[key](style) : undefined) ?? baseValue[key](base),
    ),
  );
  return values.size > 1 ? "mixed" : values.has(true) ? "on" : "off";
}

/**
 * The command value that toggles `key` on `range`: off when it is on everywhere, else on. The
 * override is dropped (`null`) where the clip's style already gives the wanted value, so a
 * toggled-back word has no span left.
 */
export function toggleValue(state: FormatState, key: ToggleKey, base: TextStyle): SpanStyleValue_Deserialize {
  const want = state !== "on";
  const inherit = baseValue[key](base) === want;
  switch (key) {
    case "bold":
      return { key: "weight", value: inherit ? null : want ? BOLD_WEIGHT : REGULAR_WEIGHT };
    case "italic":
      return { key: "italic", value: inherit ? null : want };
    case "underline":
      return { key: "underline", value: inherit ? null : want };
  }
}

/** The size multiples of *A−* / *A+* (design §2). */
export const SIZE_STEPS = [0.5, 0.75, 1, 1.25, 1.5, 2, 3] as const;

/**
 * The next size step above (`+1`) or below (`-1`) `current`; `null` at the end of the steps.
 * A size between steps goes to the nearest step in that direction.
 */
export function nextSizeStep(current: number, direction: 1 | -1): number | null {
  const steps = direction === 1 ? SIZE_STEPS : [...SIZE_STEPS].reverse();
  return steps.find((step) => (direction === 1 ? step > current + 1e-6 : step < current - 1e-6)) ?? null;
}

/** The size multiple at the start of `range` (1 outside every size span). */
export function sizeAt(spans: readonly TextSpan[], range: ByteRange): number {
  const [first] = piecesIn(spans, range);
  return first?.size ?? 1;
}

/** The fill colour at the start of `range`: its span's colour, else the clip's fill. */
export function colorAt(spans: readonly TextSpan[], range: ByteRange, base: TextStyle): string {
  const [first] = piecesIn(spans, range);
  return first?.color ?? base.fill.color;
}

/** The value that sets the size multiple to `size`: no override for 1. */
export function sizeValue(size: number): SpanStyleValue_Deserialize {
  return { key: "size", value: size === 1 ? null : size };
}
