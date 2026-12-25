import { describe, expect, it } from "vitest";

import {
  COMPRESSOR_PRESETS,
  DEFAULT_DUCK,
  duckingOf,
  EQ_PRESETS,
  FADE_CURVES,
  fadeGain,
  FLAT_EQ,
  formatSetting,
  fxOf,
  lowCutFromSlider,
  parseSetting,
  presetOf,
  stripOf,
} from "./audioFx";

describe("defaults", () => {
  it("reads a clip without effects as neutral", () => {
    expect(fxOf(null)).toEqual({
      denoise: 0,
      noiseLearned: false,
      pitch: 0,
      enhance: 0,
      equalizer: FLAT_EQ,
      compressor: null,
      voice: null,
    });
    expect(fxOf({})).toEqual(fxOf(null));
  });

  it("keeps a strip as Rust sent it", () => {
    expect(stripOf(undefined)).toEqual({
      pan: 0,
      equalizer: FLAT_EQ,
      compressor: null,
      ducking: "trigger",
    });
    const strip = {
      pan: -0.5,
      equalizer: EQ_PRESETS.voice,
      compressor: COMPRESSOR_PRESETS.music,
      ducking: { duck: { ...DEFAULT_DUCK, amount: 20 } },
    };
    expect(stripOf(strip)).toEqual(strip);
  });

  it("names a track's part in ducking and remembers no settings for the others", () => {
    expect(duckingOf("ignore")).toEqual({ role: "ignore", duck: DEFAULT_DUCK });
    expect(duckingOf({ duck: { ...DEFAULT_DUCK, amount: 6 } })).toEqual({
      role: "duck",
      duck: { ...DEFAULT_DUCK, amount: 6 },
    });
  });
});

describe("presets", () => {
  it("recognises a preset by its values", () => {
    expect(presetOf(EQ_PRESETS, { ...FLAT_EQ })).toBe("flat");
    expect(presetOf(EQ_PRESETS, { ...EQ_PRESETS.bass })).toBe("bass");
    expect(presetOf(EQ_PRESETS, { ...FLAT_EQ, mid: 1 })).toBeNull();
    expect(presetOf(COMPRESSOR_PRESETS, { ...COMPRESSOR_PRESETS.limiter })).toBe("limiter");
  });
});

describe("fields", () => {
  it("formats and parses settings with units and a real minus sign", () => {
    expect(formatSetting(-3.46)).toBe("−3.5");
    expect(formatSetting(-0.01)).toBe("0");
    expect(formatSetting(12)).toBe("12");
    expect(parseSetting("−3,5 dB", -15, 15)).toBe(-3.5);
    expect(parseSetting("4:1", 1, 20)).toBe(4);
    expect(parseSetting("900 ms", 5, 500)).toBe(500);
    expect(parseSetting("loud", 0, 1)).toBeNull();
  });

  it("turns the low cut off below its range", () => {
    expect(lowCutFromSlider(10)).toBe(0);
    expect(lowCutFromSlider(80)).toBe(80);
    expect(lowCutFromSlider(900)).toBe(400);
  });

  it("draws every fade shape from silence to full level without going back", () => {
    for (const curve of FADE_CURVES) {
      const gains = Array.from({ length: 11 }, (_, i) => fadeGain(curve, i / 10));
      expect(gains[0]).toBeCloseTo(0);
      expect(gains[10]).toBeCloseTo(1);
      expect([...gains].sort((a, b) => a - b)).toEqual(gains);
    }
    expect(fadeGain("equalPower", 0.5)).toBeCloseTo(Math.SQRT1_2);
  });
});
