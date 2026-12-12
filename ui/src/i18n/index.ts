import type { UiLanguage } from "@/bindings";

import { en } from "./en";
import { pl } from "./pl";
import type { Translations } from "./types";

export type { Translations } from "./types";
export type { McpClient } from "./en";

/** A language with its own translation table; `system` in the preference resolves to one. */
export type Locale = Exclude<UiLanguage, "system">;

/** Translation table per locale. English is the source; every other table has the same keys. */
export const LOCALES: Readonly<Record<Locale, Translations>> = { en, pl };

/**
 * `localStorage` key of the last saved `language` preference. Rust's `preferences.json` is the
 * source of truth, but it arrives asynchronously; this copy lets the locale be picked before any
 * module reads `t` (the action registry builds its labels at module load).
 */
export const LANGUAGE_STORAGE_KEY = "cutframe.uiLanguage";

const LANGUAGES: readonly UiLanguage[] = ["system", "en", "pl"];

/**
 * The locale for a `language` preference. `system` takes the first of the WebView's preferred
 * languages (the Windows display language first) that has a table, and English otherwise.
 */
export function resolveLocale(language: UiLanguage, systemLanguages: readonly string[]): Locale {
  if (language !== "system") return language;
  for (const tag of systemLanguages) {
    const primary = tag.toLowerCase().split("-")[0];
    if (primary === "pl" || primary === "en") return primary;
  }
  return "en";
}

function systemLanguages(): readonly string[] {
  if (typeof navigator === "undefined") return [];
  return navigator.languages.length > 0 ? navigator.languages : [navigator.language];
}

/** The locale a `language` preference shows on this computer. */
export function localeFor(language: UiLanguage): Locale {
  return resolveLocale(language, systemLanguages());
}

function storedLanguage(): UiLanguage {
  try {
    const value = window.localStorage.getItem(LANGUAGE_STORAGE_KEY);
    return LANGUAGES.find((language) => language === value) ?? "system";
  } catch {
    // Storage can be unavailable; the system language is the default.
    return "system";
  }
}

function applyDocumentLanguage(locale: Locale): void {
  if (typeof document !== "undefined") document.documentElement.lang = locale;
}

/** The locale of this session, fixed at startup so every label comes from one table. */
export const locale: Locale = resolveLocale(storedLanguage(), systemLanguages());

/** The active translation table. */
export const t: Translations = LOCALES[locale];

applyDocumentLanguage(locale);

/**
 * Records the `language` preference Rust has in effect (startup and every Save). The table is
 * picked once per session: labels built at module load (the action registry) would otherwise mix
 * two languages, so a different language takes effect at the next start. Returns `true` when that
 * restart is needed to show `language`.
 */
export function setLocale(language: UiLanguage): boolean {
  try {
    window.localStorage.setItem(LANGUAGE_STORAGE_KEY, language);
  } catch {
    // Without storage the next start follows the system language until preferences load.
  }
  return localeFor(language) !== locale;
}

/**
 * Looks up a backend key in a translation table. Keys arrive at runtime, so one this UI build does
 * not know (or an `Object.prototype` name) gets the fallback instead of the raw key.
 */
function lookup(table: Readonly<Record<string, string>>, key: string, fallback: string): string {
  return Object.hasOwn(table, key) ? (table[key] ?? fallback) : fallback;
}

/** Display text for a `HistoryLabel` key, e.g. `"addTrack"` → "Add Track". */
export function historyLabelText(label: string): string {
  return lookup(t.history.labels, label, t.history.unknown);
}

/** Display text for an `IpcError.kind`. */
export function errorKindText(kind: string): string {
  return lookup(t.errors.kinds, kind, t.errors.unknown);
}

/** Display text for a `MediaErrorKind`, e.g. `"damaged"` → "the file is damaged". */
export function mediaErrorText(kind: string): string {
  return lookup(t.mediaBin.errors, kind, t.mediaBin.unknownError);
}

/** Display text for a `JobStage`. */
export function jobStageText(stage: string): string {
  return lookup(t.mediaBin.job.stages, stage, t.mediaBin.job.unknownStage);
}
