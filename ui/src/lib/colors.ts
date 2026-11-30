/**
 * The colour palette of timeline markers and clip labels (F2.88, F2.92). Values are `#rrggbbaa`,
 * the form `Rgba8` serialises to, so they can go straight to a command or a canvas fill.
 */
export type PaletteColor = { id: string; value: string };

export const MARKER_COLORS: readonly PaletteColor[] = [
  { id: "amber", value: "#f59e0bff" },
  { id: "red", value: "#ef4444ff" },
  { id: "green", value: "#22c55eff" },
  { id: "blue", value: "#3b82f6ff" },
  { id: "violet", value: "#8b5cf6ff" },
  { id: "gray", value: "#9ca3afff" },
];

export const CLIP_COLORS: readonly PaletteColor[] = [
  { id: "red", value: "#ef4444ff" },
  { id: "orange", value: "#f97316ff" },
  { id: "amber", value: "#f59e0bff" },
  { id: "green", value: "#22c55eff" },
  { id: "teal", value: "#14b8a6ff" },
  { id: "blue", value: "#3b82f6ff" },
  { id: "violet", value: "#8b5cf6ff" },
  { id: "pink", value: "#ec4899ff" },
];

/** The default colour of a new marker. */
export const DEFAULT_MARKER_COLOR = MARKER_COLORS[0]?.value ?? "#f59e0bff";

/** The palette entry after `value`, wrapping; the first colour for a value not in the palette. */
export function nextPaletteColor(palette: readonly PaletteColor[], value: string): string {
  const index = palette.findIndex((color) => color.value === value);
  return palette[(index + 1) % palette.length]?.value ?? value;
}
