import { describe, expect, it } from "vitest";

import { TEXT_RANGES } from "@/features/text/textStyle";
import { CAPTION_PRESETS, DEFAULT_TEXT_STYLE, presetOf, presetStyle, sameStyle } from "./presets";

const BUNDLED = ["Anton", "Bebas Neue", "Lobster", "Montserrat", "Noto Sans"];
const inRange = (value: number | null, [min, max]: readonly [number, number]) =>
  value !== null && value >= min && value <= max;

describe("caption presets (F3.03)", () => {
  it("has 4 to 6 presets with unique ids and translated names", () => {
    expect(CAPTION_PRESETS.length).toBeGreaterThanOrEqual(4);
    expect(CAPTION_PRESETS.length).toBeLessThanOrEqual(6);
    const ids = CAPTION_PRESETS.map((preset) => preset.id);
    expect(new Set(ids).size).toBe(ids.length);
    for (const { id, name } of CAPTION_PRESETS) {
      expect(name.en.trim(), id).not.toBe("");
      expect(name.pl.trim(), id).not.toBe("");
    }
  });

  it("uses bundled fonts and values inside Rust's ranges", () => {
    for (const { style } of CAPTION_PRESETS) {
      expect(BUNDLED).toContain(style.font.family);
      expect(inRange(style.size, TEXT_RANGES.size)).toBe(true);
      expect(inRange(style.wrapWidth, TEXT_RANGES.wrapWidth)).toBe(true);
      expect(inRange(style.lineSpacing, TEXT_RANGES.lineSpacing)).toBe(true);
      expect(inRange(style.stroke.width, TEXT_RANGES.strokeWidth)).toBe(true);
      expect(inRange(style.shadow.distance, TEXT_RANGES.shadowLength)).toBe(true);
      expect(inRange(style.background.padding, TEXT_RANGES.backgroundLength)).toBe(true);
      expect(style.highlight.color).toMatch(/^#[0-9a-f]{8}$/);
    }
  });

  it("offers karaoke presets with the highlight on", () => {
    expect(presetStyle("yellowKaraoke").highlight.enabled).toBe(true);
    expect(presetStyle("shortsPop").highlight.boxEnabled).toBe(true);
    expect(presetStyle("clean").highlight.enabled).toBe(false);
  });

  it("recognises a preset's style whatever its key order, and not an edited one", () => {
    const style = presetStyle("box");
    const { highlight, ...rest } = style;
    expect(presetOf({ highlight, ...rest })).toBe("box");
    expect(presetOf({ ...style, size: 0.2 })).toBeNull();
    expect(presetOf(DEFAULT_TEXT_STYLE)).toBeNull();
    expect(sameStyle(style, presetStyle("clean"))).toBe(false);
  });
});
