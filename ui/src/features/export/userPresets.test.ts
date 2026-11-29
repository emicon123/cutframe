import { beforeEach, describe, expect, it } from "vitest";

import { PRESETS } from "./presets";
import {
  deleteUserPreset,
  findPresetByName,
  normalizePresetName,
  parseUserPresets,
  readUserPresets,
  savedChoices,
  saveUserPreset,
  type UserPreset,
  withSavedPreset,
} from "./userPresets";

const KEY = "export.userPresets.v1";

const vlog: UserPreset = {
  id: "a",
  name: "Vlog",
  choice: { ...PRESETS.youtube1080, frameRate: { num: 60, den: 1 }, encoder: "nvenc" },
  customMbps: null,
};

describe("parseUserPresets", () => {
  it("reads what was saved", () => {
    expect(parseUserPresets(JSON.stringify([vlog]))).toEqual([vlog]);
  });

  it("treats missing, broken or non-list storage as no presets", () => {
    expect(parseUserPresets(null)).toEqual([]);
    expect(parseUserPresets("{not json")).toEqual([]);
    expect(parseUserPresets(JSON.stringify({ presets: [vlog] }))).toEqual([]);
  });

  it("drops records with unknown enum keys or a wrong shape and keeps the rest", () => {
    const bad = [
      { ...vlog, id: "b", name: "AV1", choice: { ...vlog.choice, codec: "av1" } },
      { ...vlog, id: "c", name: "8K", choice: { ...vlog.choice, resolution: "p4320" } },
      { ...vlog, id: "d", name: "Q", choice: { ...vlog.choice, quality: "ultra" } },
      { ...vlog, id: "e", name: "Enc", choice: { ...vlog.choice, encoder: "videoToolbox" } },
      { ...vlog, id: "f", name: "Rate", choice: { ...vlog.choice, frameRate: { num: 0, den: 1 } } },
      { ...vlog, id: "", name: "No id" },
      { ...vlog, id: "g", name: "   " },
      { ...vlog, id: "h", name: "x".repeat(61) },
      { ...vlog, id: "i", name: "Bitrate", customMbps: 12 },
      "junk",
      null,
    ];
    expect(parseUserPresets(JSON.stringify([...bad, vlog]))).toEqual([vlog]);
  });

  it("keeps the first of two records with the same name in any case", () => {
    const twin = { ...vlog, id: "b", name: "VLOG" };
    expect(parseUserPresets(JSON.stringify([vlog, twin]))).toEqual([vlog]);
  });

  it("forgets a bitrate text unless the quality is custom", () => {
    const stray = { ...vlog, customMbps: "12" };
    expect(parseUserPresets(JSON.stringify([stray]))[0]?.customMbps).toBeNull();
    const custom = { ...vlog, choice: { ...vlog.choice, quality: "custom" }, customMbps: "7.5" };
    expect(parseUserPresets(JSON.stringify([custom]))[0]?.customMbps).toBe("7.5");
  });
});

describe("names", () => {
  it("are trimmed and 1 to 60 characters", () => {
    expect(normalizePresetName("  Vlog  ")).toBe("Vlog");
    expect(normalizePresetName("   ")).toBeNull();
    expect(normalizePresetName("x".repeat(60))).toHaveLength(60);
    expect(normalizePresetName("x".repeat(61))).toBeNull();
  });

  it("are found without case", () => {
    expect(findPresetByName([vlog], " vLOG ")).toBe(vlog);
    expect(findPresetByName([vlog], "Shorts")).toBeUndefined();
  });
});

describe("withSavedPreset", () => {
  it("appends a new name with the new id", () => {
    const { presets, saved } = withSavedPreset([vlog], "4K", PRESETS.youtube4k, "12", "b");
    expect(saved).toEqual({ id: "b", name: "4K", choice: PRESETS.youtube4k, customMbps: null });
    expect(presets).toEqual([vlog, saved]);
  });

  it("replaces a same-named preset in place and keeps its id", () => {
    const other = { ...vlog, id: "z", name: "Other" };
    const choice = { ...PRESETS.youtube1080, quality: "custom" as const };
    const { presets, saved } = withSavedPreset([vlog, other], "VLOG", choice, " 7.5 ", "b");
    expect(saved).toEqual({ id: "a", name: "VLOG", choice, customMbps: "7.5" });
    expect(presets).toEqual([saved, other]);
  });
});

describe("savedChoices", () => {
  it("gives each preset its select key and parsed custom bitrate", () => {
    const custom = {
      ...vlog,
      id: "b",
      name: "C",
      choice: { ...vlog.choice, quality: "custom" as const },
      customMbps: "7,5",
    };
    expect(savedChoices([vlog, custom])).toEqual([
      { key: "user:a", choice: vlog.choice, customKbps: null },
      { key: "user:b", choice: custom.choice, customKbps: 7500 },
    ]);
  });
});

describe("storage", () => {
  beforeEach(() => window.localStorage.clear());

  it("saves, replaces and deletes presets in localStorage", () => {
    const first = saveUserPreset("Vlog", vlog.choice, "12");
    expect(readUserPresets()).toEqual(first.presets);
    const second = saveUserPreset("vlog", PRESETS.youtube4k, "12");
    expect(second.saved.id).toBe(first.saved.id);
    expect(readUserPresets()).toEqual([second.saved]);
    expect(deleteUserPreset(second.saved.id)).toEqual([]);
    expect(window.localStorage.getItem(KEY)).toBe("[]");
  });
});
