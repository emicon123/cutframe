/**
 * Caption style presets (F3.03; design `captions.md` §6): whole `TextStyle` values the UI sends
 * with `setTextStyle({ key: "style" })` or as the style of new captions. Like the title styles in
 * `features/text/presets.ts`, the data and names come from Rust's text library through the
 * bindings (design `text-advanced.md` §6.3).
 */
import { TEXT_LIBRARY, type TextStyle } from "@/bindings";
import { DEFAULT_HIGHLIGHT, DEFAULT_TEXT_STYLE, type LocalizedText } from "@/features/text/presets";

/** Re-exported for the caption code that imports the defaults from here. */
export { DEFAULT_HIGHLIGHT, DEFAULT_TEXT_STYLE };

export type CaptionPresetId = (typeof TEXT_LIBRARY.captionStyles)[number]["id"];

export type CaptionPreset = { id: CaptionPresetId; name: LocalizedText; style: TextStyle };

/** In display order. */
export const CAPTION_PRESETS: readonly CaptionPreset[] = TEXT_LIBRARY.captionStyles;

export const DEFAULT_PRESET: CaptionPresetId = "clean";

export function presetStyle(id: CaptionPresetId): TextStyle {
  return (CAPTION_PRESETS.find((preset) => preset.id === id) ?? TEXT_LIBRARY.captionStyles[0]).style;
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
