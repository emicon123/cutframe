import { t, type Translations } from "@/i18n";

/**
 * Names Rust gives new projects and tracks (`DEFAULT_PROJECT_NAME`, `Project::next_track_name`).
 * They are stored in English so a project file reads the same in every UI language; the UI shows
 * them translated and stores whatever the user types instead.
 */
const DEFAULT_PROJECT_NAME = "Untitled project";
const TRACK_PREFIXES = {
  Video: "video",
  Audio: "audio",
  Text: "text",
  Captions: "captions",
  Adjustment: "adjustment",
} as const;
const TRACK_NAME = /^(Video|Audio|Text|Captions|Adjustment)( \d+)?$/;

/** The project name as shown: the default name in the UI language, any other name as stored. */
export function displayProjectName(name: string, table: Translations = t): string {
  return name === DEFAULT_PROJECT_NAME ? table.defaultNames.project : name;
}

/** The track name as shown: a default `<Kind> <n>` name in the UI language, any other as stored. */
export function displayTrackName(name: string, table: Translations = t): string {
  const match = TRACK_NAME.exec(name);
  if (!match) return name;
  const prefix = TRACK_PREFIXES[match[1] as keyof typeof TRACK_PREFIXES];
  return `${table.defaultNames.tracks[prefix]}${match[2] ?? ""}`;
}
