import { afterEach, describe, expect, it } from "vitest";

import type { HistoryLabel, IpcError, JobStage, MediaErrorKind } from "@/bindings";

import { en } from "./en";
import {
  errorKindText,
  historyLabelText,
  jobStageText,
  LANGUAGE_STORAGE_KEY,
  type Locale,
  LOCALES,
  locale,
  mediaErrorText,
  resolveLocale,
  setLocale,
  t,
} from "./index";
import { count, pl } from "./pl";

describe("historyLabelText", () => {
  it.each<[HistoryLabel, string]>([
    ["addTrack", "Add Track"],
    ["removeTrack", "Remove Track"],
    ["renameTrack", "Rename Track"],
    ["renameProject", "Rename Project"],
    ["setProjectSettings", "Change Project Settings"],
    ["importMedia", "Import Media"],
    ["removeMedia", "Remove Media"],
    ["relinkMedia", "Relink Media"],
    ["addClips", "Add Clips"],
    ["addMarker", "Add Marker"],
    ["removeMarker", "Remove Marker"],
    ["updateMarker", "Edit Marker"],
    ["renameClip", "Rename Clip"],
    ["setClipColor", "Change Clip Colour"],
    ["setClipDuration", "Set Clip Length"],
    ["rippleTrimClip", "Ripple Trim Clip"],
    ["pasteAttributes", "Paste Attributes"],
  ])("translates %s", (label, text) => {
    expect(historyLabelText(label)).toBe(text);
    expect(t.edit.undoAction(historyLabelText(label))).toBe(`Undo ${text}`);
  });

  it("falls back to generic text for an unknown key, never the raw key", () => {
    expect(historyLabelText("moveClip")).toBe(t.history.unknown);
    expect(historyLabelText("toString")).toBe(t.history.unknown);
  });
});

describe("errorKindText", () => {
  it.each<IpcError["kind"]>([
    "invalidEdit",
    "unavailable",
    "internal",
    "fileNotFound",
    "malformedProject",
    "projectTooNew",
    "invalidProject",
    "io",
    "cancelled",
    "overlap",
    "trackLocked",
    "mediaTooShort",
    "updateRejected",
    "updateNotWritable",
  ])("translates %s", (kind) => {
    expect(errorKindText(kind)).toBe(t.errors.kinds[kind]);
    expect(errorKindText(kind)).not.toBe(kind);
  });

  it("falls back to generic text for an unknown kind", () => {
    expect(errorKindText("madeUpKind")).toBe(t.errors.unknown);
    expect(errorKindText("constructor")).toBe(t.errors.unknown);
  });
});

describe("mediaErrorText", () => {
  it.each<MediaErrorKind>([
    "fileNotFound",
    "accessDenied",
    "unsupportedPath",
    "unsupportedFormat",
    "unsupportedCodec",
    "damaged",
    "tooManyFiles",
    "kindMismatch",
  ])("translates %s", (kind) => {
    expect(mediaErrorText(kind)).toBe(t.mediaBin.errors[kind]);
    expect(mediaErrorText(kind)).not.toBe(kind);
  });

  it("falls back to generic text for an unknown kind", () => {
    expect(mediaErrorText("diskEjected")).toBe(t.mediaBin.unknownError);
    expect(mediaErrorText("hasOwnProperty")).toBe(t.mediaBin.unknownError);
  });
});

describe("jobStageText", () => {
  it.each<JobStage>(["probing", "generatingPreviews", "checkingMedia", "searchingFolder"])(
    "translates %s",
    (stage) => {
      expect(jobStageText(stage)).toBe(t.mediaBin.job.stages[stage]);
    },
  );

  it("falls back to generic text for an unknown stage", () => {
    expect(jobStageText("renderingExport")).toBe(t.mediaBin.job.unknownStage);
  });
});

/** Every key path of a table, with `()` for a function and `""` for a string. */
function shape(value: unknown, path = ""): string[] {
  if (typeof value === "function") return [`${path}()`];
  if (typeof value === "string") return [path];
  return Object.entries(value as Record<string, unknown>).flatMap(([key, child]) =>
    shape(child, path ? `${path}.${key}` : key),
  );
}

describe("translation tables", () => {
  it.each(Object.keys(LOCALES) as Locale[])("%s has exactly the keys of the English table", (name) => {
    expect(shape(LOCALES[name])).toEqual(shape(en));
  });

  it("has no empty strings in any table", () => {
    for (const table of Object.values(LOCALES)) {
      const empty = shape(table).filter((path) => {
        if (path.endsWith("()")) return false;
        const text = path
          .split(".")
          .reduce<unknown>((node, key) => (node as Record<string, unknown>)[key], table);
        return text === "";
      });
      expect(empty).toEqual([]);
    }
  });
});

describe("Polish plural forms", () => {
  it.each<[number, string]>([
    [0, "0 plików"],
    [1, "1 plik"],
    [2, "2 pliki"],
    [4, "4 pliki"],
    [5, "5 plików"],
    [12, "12 plików"],
    [22, "22 pliki"],
    [25, "25 plików"],
    [104, "104 pliki"],
  ])("%i", (n, text) => {
    expect(count(n, "plik", "pliki", "plików")).toBe(text);
    expect(pl.preferences.cache.files(n)).toBe(text);
  });

  it("uses them in counted messages", () => {
    expect(pl.mediaBin.result.added(3)).toBe("Zaimportowano 3 pliki");
    expect(pl.mediaBin.result.failed(1)).toBe("Nie udało się zaimportować 1 pliku");
    expect(pl.mediaBin.result.failed(5)).toBe("Nie udało się zaimportować 5 plików");
    expect(pl.status.droppedFrames(2)).toBe("2 pominięte klatki");
    expect(pl.inspector.clip(1)).toBe("Klip");
    expect(pl.inspector.clip(7)).toBe("7 klipów");
  });
});

describe("resolveLocale", () => {
  it("keeps an explicit language whatever the system uses", () => {
    expect(resolveLocale("pl", ["en-US"])).toBe("pl");
    expect(resolveLocale("en", ["pl-PL"])).toBe("en");
  });

  it.each<[readonly string[], Locale]>([
    [["pl-PL", "en-US"], "pl"],
    [["pl"], "pl"],
    [["en-GB", "pl-PL"], "en"],
    [["de-DE", "pl-PL"], "pl"],
    [["de-DE", "fr-FR"], "en"],
    [[], "en"],
  ])("system with %j is %s", (languages, expected) => {
    expect(resolveLocale("system", languages)).toBe(expected);
  });
});

describe("setLocale", () => {
  afterEach(() => window.localStorage.clear());

  it("remembers the language for the next start and reports when that start is needed", () => {
    // Tests run with the English table (jsdom's navigator language is en-US).
    expect(locale).toBe("en");
    expect(setLocale("en")).toBe(false);
    expect(window.localStorage.getItem(LANGUAGE_STORAGE_KEY)).toBe("en");
    expect(setLocale("pl")).toBe(true);
    expect(window.localStorage.getItem(LANGUAGE_STORAGE_KEY)).toBe("pl");
    expect(t).toBe(en);
  });
});
