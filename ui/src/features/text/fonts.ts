/**
 * The font families for the font picker (F2.04, F2.05; design `text.md` §2, §4): `listFonts` is
 * fetched once and again after an import. Grouping, search and the missing-font check are pure.
 * Family names are font data, shown as they are (ADR-0003 §5).
 */
import { create } from "zustand";

import { commands, type FontFamilyInfo, type FontImport, type FontSource } from "@/bindings";
import { t } from "@/i18n";
import { run } from "@/stores/appStore";
import { showToast } from "@/stores/toastStore";

/** The picker's groups, in display order. */
export const FONT_GROUPS: readonly FontSource[] = ["bundled", "imported", "system"];

export type FontGroup = { source: FontSource; families: FontFamilyInfo[] };

/**
 * The families matching `query` (every word, case-insensitively, anywhere in the name), grouped
 * by source in `FONT_GROUPS` order; empty groups are left out. Order within a group is kept
 * (`listFonts` sorts by name).
 */
export function groupFonts(fonts: readonly FontFamilyInfo[], query: string): FontGroup[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const matching = fonts.filter((font) => {
    const name = font.family.toLowerCase();
    return words.every((word) => name.includes(word));
  });
  return FONT_GROUPS.flatMap((source) => {
    const families = matching.filter((font) => font.source === source);
    return families.length > 0 ? [{ source, families }] : [];
  });
}

/**
 * Whether `family` is not in the font list, so the title renders with the default family and the
 * picker shows a badge. Unknown (`false`) until the list has loaded. Rust matches family names
 * case-insensitively.
 */
export function isMissingFont(fonts: readonly FontFamilyInfo[] | null, family: string): boolean {
  if (fonts === null) return false;
  const wanted = family.toLowerCase();
  return !fonts.some((font) => font.family.toLowerCase() === wanted);
}

type FontStore = {
  /** `null` until the first `listFonts` answered. */
  fonts: FontFamilyInfo[] | null;
};

export const useFontStore = create<FontStore>()(() => ({ fonts: null }));

let loading: Promise<void> | null = null;

/** Fetches the font list (again with `force`, after an import). Failures are reported. */
export function loadFonts(force = false): Promise<void> {
  if (loading && !force) return loading;
  if (!force && useFontStore.getState().fonts !== null) return Promise.resolve();
  const request = run(commands.listFonts()).then((fonts) => {
    if (fonts) useFontStore.setState({ fonts });
  });
  loading = request.finally(() => {
    if (loading === request) loading = null;
  });
  return request;
}

/** Fetches the font list again if it was fetched before: opening a project can add fonts. */
export function refreshFonts(): void {
  if (loading || useFontStore.getState().fonts !== null) void loadFonts(true);
}

/** Forgets the cached list (tests). */
export function resetFonts(): void {
  loading = null;
  useFontStore.setState({ fonts: null });
}

/** The toast after an import: how many families came in and which files were rejected. */
export function importToast(result: FontImport): {
  text: string;
  detail?: string;
  tone: "success" | "error";
} {
  const rejected = result.rejected.map((file) => {
    const name = file.path.split(/[\\/]/).pop() ?? file.path;
    return `${name}: ${t.text.fonts.reasons[file.reason]}`;
  });
  if (rejected.length === 0) return { tone: "success", text: t.text.fonts.imported(result.families.length) };
  return { tone: "error", text: t.text.fonts.rejected(rejected.length), detail: rejected.join("\n") };
}

/**
 * *Import font…*: the file dialog, then the list is fetched again. Resolves the first imported
 * family (the picker applies it to the selection), or `null` when cancelled or nothing came in.
 */
export async function importFontsFromDialog(): Promise<string | null> {
  const result = await run(commands.importFontsDialog(t.text.fonts.filter));
  if (!result) return null;
  await loadFonts(true);
  showToast(importToast(result));
  return result.families[0] ?? null;
}
