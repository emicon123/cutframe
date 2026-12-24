/**
 * The languages the auto captions dialog offers (design `captions.md` §6). The codes are whisper's
 * (ISO 639-1); names come from `Intl.DisplayNames` in the UI locale, so no language name is text
 * from Rust or a table to translate.
 */

/** "Detect automatically": `language: null` in `TranscriptionSettings`. */
export const AUTO_LANGUAGE = "auto";

/** Polish and English first (the author's languages), then other common European ones. */
export const LANGUAGE_CODES: readonly string[] = [
  "pl",
  "en",
  "de",
  "es",
  "fr",
  "it",
  "pt",
  "nl",
  "uk",
  "cs",
  "sk",
  "sv",
  "no",
  "da",
  "fi",
  "hu",
  "ro",
  "lt",
  "ja",
];

/** The name of `code` in `locale`, capitalised ("polski" → "Polski"); the code itself if unknown. */
export function languageName(code: string, locale: string): string {
  try {
    const name = new Intl.DisplayNames([locale], { type: "language" }).of(code);
    if (name && name !== code) return name.charAt(0).toLocaleUpperCase(locale) + name.slice(1);
  } catch {
    // An engine without `Intl.DisplayNames` data shows the code.
  }
  return code;
}

/** The offered codes with their names, sorted by name after the UI locale's own language. */
export function languageOptions(locale: string): { code: string; name: string }[] {
  const options = LANGUAGE_CODES.map((code) => ({ code, name: languageName(code, locale) }));
  const own = options.filter((option) => option.code === locale);
  const rest = options
    .filter((option) => option.code !== locale)
    .sort((a, b) => a.name.localeCompare(b.name, locale));
  return [...own, ...rest];
}

const LANGUAGE_KEY = "captions.language.v1";

/** The last language the user transcribed with, else the UI locale's (design §2). */
export function initialLanguage(
  locale: string,
  storage: Pick<Storage, "getItem"> | null = safeStorage(),
): string {
  let stored: string | null;
  try {
    stored = storage?.getItem(LANGUAGE_KEY) ?? null;
  } catch {
    stored = null;
  }
  if (stored === AUTO_LANGUAGE || (stored !== null && LANGUAGE_CODES.includes(stored))) return stored;
  return LANGUAGE_CODES.includes(locale) ? locale : AUTO_LANGUAGE;
}

export function rememberLanguage(
  code: string,
  storage: Pick<Storage, "setItem"> | null = safeStorage(),
): void {
  try {
    storage?.setItem(LANGUAGE_KEY, code);
  } catch {
    // Blocked storage: the choice lasts for this dialog only.
  }
}

/** The `language` of `TranscriptionSettings` for a picked option. */
export function languageSetting(code: string): string | null {
  return code === AUTO_LANGUAGE ? null : code;
}

/** Whether *Keep filler words* works for a picked option: Rust knows how to ask in these only. */
export const canKeepFillers = (code: string): boolean => code === "pl" || code === "en";

function safeStorage(): Storage | null {
  try {
    return typeof window === "undefined" ? null : window.localStorage;
  } catch {
    return null;
  }
}
