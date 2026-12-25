import { afterEach, describe, expect, it } from "vitest";

import { type FontFamilyInfo, mockCommands } from "@/bindings";
import { t } from "@/i18n";

import {
  groupFonts,
  importToast,
  isMissingFont,
  loadFonts,
  refreshFonts,
  resetFonts,
  useFontStore,
} from "./fonts";

const font = (family: string, source: FontFamilyInfo["source"]): FontFamilyInfo => ({
  family,
  source,
  styles: [{ weight: 400, italic: false }],
});

const FONTS = [
  font("Anton", "bundled"),
  font("Arial", "system"),
  font("Bebas Neue", "bundled"),
  font("My Brand Sans", "imported"),
  font("Noto Sans", "bundled"),
  font("Segoe UI", "system"),
];

afterEach(resetFonts);

describe("groupFonts", () => {
  it("groups by source in the order Bundled, Imported, System, keeping the name order", () => {
    expect(groupFonts(FONTS, "").map((g) => [g.source, g.families.map((f) => f.family)])).toEqual([
      ["bundled", ["Anton", "Bebas Neue", "Noto Sans"]],
      ["imported", ["My Brand Sans"]],
      ["system", ["Arial", "Segoe UI"]],
    ]);
  });

  it("filters by every word, case-insensitively, and drops empty groups", () => {
    expect(groupFonts(FONTS, "SANS").map((g) => g.families.map((f) => f.family))).toEqual([
      ["Noto Sans"],
      ["My Brand Sans"],
    ]);
    expect(groupFonts(FONTS, "  sans  brand ").flatMap((g) => g.families.map((f) => f.family))).toEqual([
      "My Brand Sans",
    ]);
    expect(groupFonts(FONTS, "zzz")).toEqual([]);
  });
});

describe("isMissingFont", () => {
  it("is unknown until the list has loaded", () => {
    expect(isMissingFont(null, "Whatever")).toBe(false);
  });

  it("compares family names case-insensitively", () => {
    expect(isMissingFont(FONTS, "noto sans")).toBe(false);
    expect(isMissingFont(FONTS, "Comic Neue")).toBe(true);
  });
});

describe("importToast", () => {
  it("reports the imported families", () => {
    expect(importToast({ families: ["A", "B"], rejected: [] })).toEqual({
      tone: "success",
      text: t.text.fonts.imported(2),
    });
  });

  it("lists rejected files with their reason", () => {
    const toast = importToast({
      families: [],
      rejected: [
        { path: "C:\\fonts\\notes.txt", reason: "notAFont" },
        { path: "D:/x/locked.ttf", reason: "unreadable" },
      ],
    });
    expect(toast.tone).toBe("error");
    expect(toast.text).toBe(t.text.fonts.rejected(2));
    expect(toast.detail).toBe(
      `notes.txt: ${t.text.fonts.reasons.notAFont}\nlocked.ttf: ${t.text.fonts.reasons.unreadable}`,
    );
  });
});

describe("loadFonts", () => {
  it("fetches the list once, and again when forced", async () => {
    let calls = 0;
    mockCommands({ listFonts: () => (calls++, FONTS) });
    await Promise.all([loadFonts(), loadFonts()]);
    await loadFonts();
    expect(calls).toBe(1);
    expect(useFontStore.getState().fonts).toEqual(FONTS);
    await loadFonts(true);
    expect(calls).toBe(2);
  });

  it("refreshes only a list that was fetched", async () => {
    let calls = 0;
    mockCommands({ listFonts: () => (calls++, FONTS) });
    refreshFonts();
    expect(calls).toBe(0);
    await loadFonts();
    refreshFonts();
    expect(calls).toBe(2);
  });
});
