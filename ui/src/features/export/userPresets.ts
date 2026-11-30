import type { EncoderKind, ExportQuality, ExportResolution, FrameRate, VideoCodec } from "@/bindings";

import type { SavedChoice, VideoChoice } from "./presets";
import { parseMbps } from "./settings";

const USER_PRESETS_KEY = "export.userPresets.v1";

/** The longest preset name, after trimming. */
export const MAX_PRESET_NAME = 60;

/**
 * A video preset the user saved (F2.101): the dialog's video fields and, for a custom quality, the
 * bitrate text. Never a range, cover, name or folder. A per-user UI preference in `localStorage`,
 * like the last export folder (`folder.ts`); not project data.
 */
export type UserPreset = {
  id: string;
  name: string;
  choice: VideoChoice;
  /** The custom bitrate in Mbps as typed, when `choice.quality` is `custom`; else `null`. */
  customMbps: string | null;
};

// `Record<Union, true>` makes the compiler list every key, so a new enum value cannot be forgotten.
const CODECS: Record<VideoCodec, true> = { h264: true, hevc: true };
const RESOLUTIONS: Record<ExportResolution, true> = {
  project: true,
  p480: true,
  p720: true,
  p1080: true,
  p1440: true,
  p2160: true,
};
const QUALITIES: Record<ExportQuality["kind"], true> = {
  low: true,
  recommended: true,
  high: true,
  custom: true,
};
const ENCODERS: Record<EncoderKind, true> = {
  nvenc: true,
  qsv: true,
  amf: true,
  mfHardware: true,
  mfSoftware: true,
  openH264: true,
  videoToolbox: true,
  videoToolboxSoftware: true,
};

const isKey = <K extends string>(keys: Record<K, true>, value: unknown): value is K =>
  typeof value === "string" && Object.hasOwn(keys, value);

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

function parseFrameRate(value: unknown): FrameRate | null | undefined {
  if (value === null) return null;
  if (!isRecord(value)) return undefined;
  const { num, den } = value;
  return Number.isSafeInteger(num) && Number.isSafeInteger(den) && Number(num) > 0 && Number(den) > 0
    ? { num: Number(num), den: Number(den) }
    : undefined;
}

function parseChoice(value: unknown): VideoChoice | null {
  if (!isRecord(value)) return null;
  const { codec, resolution, quality, encoder } = value;
  const frameRate = parseFrameRate(value.frameRate);
  if (!isKey(CODECS, codec) || !isKey(RESOLUTIONS, resolution) || !isKey(QUALITIES, quality)) return null;
  if (frameRate === undefined || (encoder !== null && !isKey(ENCODERS, encoder))) return null;
  return { codec, resolution, frameRate, quality, encoder };
}

function parsePreset(value: unknown): UserPreset | null {
  if (!isRecord(value)) return null;
  const { id, name, customMbps } = value;
  const choice = parseChoice(value.choice);
  if (typeof id !== "string" || id === "" || choice === null) return null;
  if (typeof name !== "string" || normalizePresetName(name) !== name) return null;
  if (customMbps !== null && typeof customMbps !== "string") return null;
  return { id, name, choice, customMbps: choice.quality === "custom" ? customMbps : null };
}

/**
 * The stored presets from `raw`. Anything unreadable is dropped: the whole list when it is not
 * JSON, a record whose enum keys this version does not know (after an update) or that is malformed,
 * and later records with a name already taken.
 */
export function parseUserPresets(raw: string | null): UserPreset[] {
  if (raw === null) return [];
  let data: unknown;
  try {
    data = JSON.parse(raw);
  } catch {
    return [];
  }
  if (!Array.isArray(data)) return [];
  const presets: UserPreset[] = [];
  for (const item of data) {
    const preset = parsePreset(item);
    if (preset && !findPresetByName(presets, preset.name)) presets.push(preset);
  }
  return presets;
}

/** A name as stored: trimmed, 1–60 characters; `null` when empty or too long. */
export function normalizePresetName(name: string): string | null {
  const trimmed = name.trim();
  return trimmed.length > 0 && trimmed.length <= MAX_PRESET_NAME ? trimmed : null;
}

/** The preset with this name, compared case-insensitively after trimming. */
export function findPresetByName(presets: readonly UserPreset[], name: string): UserPreset | undefined {
  const wanted = name.trim().toLowerCase();
  return presets.find((p) => p.name.toLowerCase() === wanted);
}

/**
 * The list with `name` saved: a preset of the same name (any case) is replaced in place and keeps
 * its id; otherwise a new one with `newId` is appended. `name` must already be normalized.
 */
export function withSavedPreset(
  presets: readonly UserPreset[],
  name: string,
  choice: VideoChoice,
  customMbps: string,
  newId: string,
): { presets: UserPreset[]; saved: UserPreset } {
  const existing = findPresetByName(presets, name);
  const saved: UserPreset = {
    id: existing?.id ?? newId,
    name,
    choice,
    customMbps: choice.quality === "custom" ? customMbps.trim() : null,
  };
  const next = existing ? presets.map((p) => (p.id === existing.id ? saved : p)) : [...presets, saved];
  return { presets: next, saved };
}

/** The select value of a saved preset. */
export const userPresetKey = (preset: UserPreset) => `user:${preset.id}` as const;

/** The saved presets as `presetLabel` compares them. */
export function savedChoices(presets: readonly UserPreset[]): SavedChoice[] {
  return presets.map((p) => ({
    key: userPresetKey(p),
    choice: p.choice,
    customKbps: p.customMbps === null ? null : parseMbps(p.customMbps),
  }));
}

/** The stored presets; blocked storage means none. */
export function readUserPresets(): UserPreset[] {
  try {
    return parseUserPresets(window.localStorage.getItem(USER_PRESETS_KEY));
  } catch {
    return [];
  }
}

function writeUserPresets(presets: readonly UserPreset[]): void {
  try {
    window.localStorage.setItem(USER_PRESETS_KEY, JSON.stringify(presets));
  } catch {
    // Blocked storage: the preset lives only as long as this dialog.
  }
}

/** Saves (or replaces by name) a preset and returns the new list with the saved preset. */
export function saveUserPreset(
  name: string,
  choice: VideoChoice,
  customMbps: string,
): { presets: UserPreset[]; saved: UserPreset } {
  const result = withSavedPreset(readUserPresets(), name, choice, customMbps, crypto.randomUUID());
  writeUserPresets(result.presets);
  return result;
}

/** Deletes a preset (no undo: a UI preference, like the folder) and returns the new list. */
export function deleteUserPreset(id: string): UserPreset[] {
  const presets = readUserPresets().filter((p) => p.id !== id);
  writeUserPresets(presets);
  return presets;
}
