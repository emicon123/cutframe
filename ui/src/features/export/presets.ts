import type { EncoderKind, ExportQuality, ExportResolution, FrameRate, VideoCodec } from "@/bindings";

/**
 * What the dialog's video fields hold (export.md §2, §7). Like `VideoExportSettings`, but the
 * custom bitrate is a separate text field, so `quality` is only the choice.
 */
export type VideoChoice = {
  codec: VideoCodec;
  resolution: ExportResolution;
  /** `null`: the project rate (60 fps if the project is faster). */
  frameRate: FrameRate | null;
  quality: ExportQuality["kind"];
  /** `null`: automatic, the best available encoder with fallback. */
  encoder: EncoderKind | null;
};

export type ExportPresetId = "youtube1080" | "youtube4k" | "shorts" | "square";

/** The select value of a preset the user saved (`userPresets.ts`). */
export type UserPresetKey = `user:${string}`;

/** A preset the dialog can have picked: built-in or saved by the user. */
export type PresetPick = ExportPresetId | UserPresetKey;

/** The built-in labels with a text: the presets and Custom. */
export type PresetLabel = ExportPresetId | "custom";

/** What the preset field shows: a preset, or Custom once a field no longer matches one. */
export type PresetValue = PresetPick | "custom";

export const PRESET_IDS: readonly ExportPresetId[] = ["youtube1080", "youtube4k", "shorts", "square"];

/** A saved preset as the label logic needs it: the video fields and the custom bitrate text. */
export type SavedChoice = {
  key: UserPresetKey;
  choice: VideoChoice;
  /** The custom bitrate in kbps when `choice.quality` is `custom`, else `null`. */
  customKbps: number | null;
};

const youtube = (resolution: ExportResolution): VideoChoice => ({
  codec: "h264",
  resolution,
  frameRate: null,
  quality: "recommended",
  encoder: null,
});

/**
 * The built-in presets. Pure data: every derived number (size, bitrate, file size) comes from
 * Rust's `checkExport`. Shorts and Square are a 1080 short side, so a portrait canvas becomes
 * 1080 × 1920 and a square one 1080 × 1080 (the output aspect is always the canvas aspect).
 */
export const PRESETS: Readonly<Record<ExportPresetId, VideoChoice>> = {
  youtube1080: youtube("p1080"),
  youtube4k: youtube("p2160"),
  shorts: youtube("p1080"),
  square: youtube("p1080"),
};

/** Default preset from the canvas: portrait → Shorts, square → Square, short side ≥ 2160 → 4K, else 1080p. */
export function defaultPreset(canvas: { width: number; height: number }): ExportPresetId {
  if (canvas.height > canvas.width) return "shorts";
  if (canvas.height === canvas.width) return "square";
  return Math.min(canvas.width, canvas.height) >= 2160 ? "youtube4k" : "youtube1080";
}

export function sameFrameRate(a: FrameRate | null, b: FrameRate | null): boolean {
  if (a === null || b === null) return a === b;
  return a.num * b.den === b.num * a.den;
}

export function sameChoice(a: VideoChoice, b: VideoChoice): boolean {
  return (
    a.codec === b.codec &&
    a.resolution === b.resolution &&
    sameFrameRate(a.frameRate, b.frameRate) &&
    a.quality === b.quality &&
    a.encoder === b.encoder
  );
}

/** The user preset of `key` matches the fields (with the custom bitrate when the quality is custom). */
function savedMatches(saved: SavedChoice, choice: VideoChoice, customKbps: number | null): boolean {
  return sameChoice(choice, saved.choice) && (choice.quality !== "custom" || saved.customKbps === customKbps);
}

/**
 * The label for `choice`. Built-in presets share settings (YouTube 1080p, Shorts and Square), so
 * the picked preset (`picked`) wins while it still matches; then the first built-in, then the
 * first saved preset (`saved`) that matches; any other change shows Custom. `customKbps` is the
 * form's parsed custom bitrate (`null` when unreadable).
 */
export function presetLabel(
  choice: VideoChoice,
  picked: PresetPick,
  saved: readonly SavedChoice[] = [],
  customKbps: number | null = null,
): PresetValue {
  if (isUserPresetKey(picked)) {
    const match = saved.find((s) => s.key === picked);
    if (match && savedMatches(match, choice, customKbps)) return picked;
  } else if (sameChoice(choice, PRESETS[picked])) {
    return picked;
  }
  const builtIn = PRESET_IDS.find((id) => sameChoice(choice, PRESETS[id]));
  if (builtIn) return builtIn;
  return saved.find((s) => savedMatches(s, choice, customKbps))?.key ?? "custom";
}

export function isUserPresetKey(value: string): value is UserPresetKey {
  return value.startsWith("user:");
}
