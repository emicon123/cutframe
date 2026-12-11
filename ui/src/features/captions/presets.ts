/**
 * Caption style presets (F3.03; design `captions.md` §6): whole `TextStyle` values the UI sends
 * with `setTextStyle({ key: "style" })` or as the style of new captions. Data only; Rust validates
 * every value. Bundled fonts only (`text.md` §12), so a preset looks the same on every computer.
 * Task 0590 moves presets into the text-preset library later.
 */
import type { TextHighlight, TextStyle } from "@/bindings";

export type CaptionPresetId = "clean" | "boldOutline" | "box" | "yellowKaraoke" | "shortsPop";

export type CaptionPreset = { id: CaptionPresetId; style: TextStyle };

/** Rust's `TextHighlight::default()`: off, yellow word, pink box. */
export const DEFAULT_HIGHLIGHT: TextHighlight = {
  enabled: false,
  color: "#ffd400ff",
  boxEnabled: false,
  boxColor: "#e0245eff",
};

/** Rust's `TextStyle::default()` (Noto Sans, white, centred, wrapped, no effects). */
export const DEFAULT_TEXT_STYLE: TextStyle = {
  font: { family: "Noto Sans", weight: 400, italic: false },
  size: 0.08,
  fill: { color: "#ffffffff", gradient: { enabled: false, to: "#ffd400ff", angle: 90 } },
  underline: false,
  case: "asTyped",
  align: "center",
  letterSpacing: 0,
  lineSpacing: 1.2,
  wrap: true,
  wrapWidth: 0.9,
  stroke: { enabled: false, color: "#000000ff", width: 0.08 },
  shadow: { enabled: false, color: "#00000099", blur: 0.06, distance: 0.06, angle: 45 },
  background: { enabled: false, color: "#000000b3", padding: 0.25, cornerRadius: 0.2 },
  glow: { enabled: false, color: "#ffffffcc", radius: 0.3 },
  curve: 0,
  highlight: DEFAULT_HIGHLIGHT,
};

/** What every caption preset shares: smaller than a title, wrapped to 80 % of the width. */
const CAPTION_BASE: TextStyle = { ...DEFAULT_TEXT_STYLE, size: 0.055, lineSpacing: 1.15, wrapWidth: 0.8 };

const BLACK_STROKE = (width: number) => ({ enabled: true, color: "#000000ff", width });

export const CAPTION_PRESETS: readonly CaptionPreset[] = [
  {
    id: "clean",
    style: {
      ...CAPTION_BASE,
      font: { family: "Noto Sans", weight: 600, italic: false },
      shadow: { enabled: true, color: "#000000b3", blur: 0.12, distance: 0.04, angle: 90 },
    },
  },
  {
    id: "boldOutline",
    style: {
      ...CAPTION_BASE,
      font: { family: "Montserrat", weight: 800, italic: false },
      size: 0.06,
      stroke: BLACK_STROKE(0.12),
    },
  },
  {
    id: "box",
    style: {
      ...CAPTION_BASE,
      font: { family: "Noto Sans", weight: 500, italic: false },
      size: 0.05,
      background: { enabled: true, color: "#000000b3", padding: 0.3, cornerRadius: 0.2 },
    },
  },
  {
    id: "yellowKaraoke",
    style: {
      ...CAPTION_BASE,
      font: { family: "Montserrat", weight: 700, italic: false },
      size: 0.06,
      stroke: BLACK_STROKE(0.1),
      highlight: { ...DEFAULT_HIGHLIGHT, enabled: true },
    },
  },
  {
    id: "shortsPop",
    style: {
      ...CAPTION_BASE,
      font: { family: "Anton", weight: 400, italic: false },
      size: 0.075,
      case: "upper",
      stroke: BLACK_STROKE(0.14),
      shadow: { enabled: true, color: "#00000099", blur: 0.08, distance: 0.06, angle: 90 },
      highlight: { ...DEFAULT_HIGHLIGHT, enabled: true, color: "#ffffffff", boxEnabled: true },
    },
  },
];

export const DEFAULT_PRESET: CaptionPresetId = "clean";

export function presetStyle(id: CaptionPresetId): TextStyle {
  return (CAPTION_PRESETS.find((preset) => preset.id === id) ?? CAPTION_PRESETS[0])?.style ?? CAPTION_BASE;
}

/** Deep equality of two styles (plain JSON data), so the preset row can mark the one in use. */
export function sameStyle(a: TextStyle, b: TextStyle): boolean {
  return (
    JSON.stringify(a, Object.keys(flatKeys(a)).sort()) === JSON.stringify(b, Object.keys(flatKeys(b)).sort())
  );
}

/** Every key at every depth, for a key-order independent `JSON.stringify`. */
function flatKeys(value: unknown, keys: Record<string, true> = {}): Record<string, true> {
  if (value && typeof value === "object") {
    for (const [key, child] of Object.entries(value)) {
      keys[key] = true;
      flatKeys(child, keys);
    }
  }
  return keys;
}

/** The preset whose style `style` is, or `null` when it was changed by hand. */
export function presetOf(style: TextStyle): CaptionPresetId | null {
  return CAPTION_PRESETS.find((preset) => sameStyle(preset.style, style))?.id ?? null;
}
