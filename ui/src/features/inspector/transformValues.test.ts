import { describe, expect, it } from "vitest";

import { CLIP_SCALE_MAX, CLIP_SCALE_MIN } from "@/bindings";

import {
  activeCropPreset,
  colorFromInput,
  colorToInput,
  cropForRatio,
  cropWith,
  DEFAULT_VISUAL,
  formatColor,
  formatCropInset,
  formatDecimal,
  formatOpacity,
  formatPosition,
  formatScale,
  isOffDefault,
  isValidCrop,
  NO_CROP,
  parseBlur,
  parseColor,
  parseOpacity,
  parsePosition,
  parseScale,
  positionFromPixels,
  positionToPixels,
  rotate90,
  SCALE_SLIDER_MAX,
  scaleFromPercent,
  scaleToSlider,
  scaleWith,
  sliderToScale,
  VISUAL_KEYS,
  withSignOf,
} from "./transformValues";

describe("formatDecimal", () => {
  it("drops trailing zeros and negative zero", () => {
    expect(formatDecimal(12.5)).toBe("12.5");
    expect(formatDecimal(100)).toBe("100");
    expect(formatDecimal(99.99999)).toBe("100");
    expect(formatDecimal(-0.01)).toBe("0");
  });
});

describe("position in canvas pixels", () => {
  it("converts canvas pixels to fractions of the canvas side and back exactly", () => {
    expect(positionToPixels(0.25, 1920)).toBe(480);
    expect(positionFromPixels(480, 1920)).toBe(0.25);
    expect(positionFromPixels(-270, 1080)).toBe(-0.25);
    for (const px of [1, 100, -333, 959.5]) {
      expect(positionToPixels(positionFromPixels(px, 1920), 1920)).toBeCloseTo(px, 9);
    }
  });

  it("shows f32-rounded fractions as the pixels typed", () => {
    // 100 px of 1920 stored as f32 comes back as 99.99999…
    const stored = Math.fround(100 / 1920);
    expect(formatPosition(stored, 1920)).toBe("100");
    expect(formatPosition(0, 1080)).toBe("0");
  });

  it("parses pixels with a unit and rejects text", () => {
    expect(parsePosition("192 px", 1920)).toBe(0.1);
    expect(parsePosition("-54", 1080)).toBe(-0.05);
    expect(parsePosition("left", 1920)).toBeNull();
  });
});

describe("scale in percent", () => {
  it("clamps the magnitude to 1 % ..= 10 000 % and keeps the sign", () => {
    expect(scaleFromPercent(150)).toBe(1.5);
    expect(scaleFromPercent(-50)).toBe(-0.5);
    expect(scaleFromPercent(0)).toBe(CLIP_SCALE_MIN);
    expect(scaleFromPercent(0.1)).toBe(CLIP_SCALE_MIN);
    expect(scaleFromPercent(-0.1)).toBe(-CLIP_SCALE_MIN);
    expect(scaleFromPercent(50_000)).toBe(CLIP_SCALE_MAX);
    expect(scaleFromPercent(-50_000)).toBe(-CLIP_SCALE_MAX);
  });

  it("formats and parses signed percent", () => {
    expect(formatScale(1)).toBe("100");
    expect(formatScale(-0.5)).toBe("-50");
    expect(formatScale(0.125)).toBe("12.5");
    expect(parseScale("200 %")).toBe(2);
    expect(parseScale("-100")).toBe(-1);
    expect(parseScale("big")).toBeNull();
  });

  it("maps the logarithmic slider over the whole range with a detent at 100 %", () => {
    expect(scaleToSlider(CLIP_SCALE_MIN)).toBe(0);
    expect(scaleToSlider(CLIP_SCALE_MAX)).toBe(SCALE_SLIDER_MAX);
    expect(scaleToSlider(1)).toBe(SCALE_SLIDER_MAX / 2);
    expect(scaleToSlider(-1)).toBe(SCALE_SLIDER_MAX / 2);
    expect(sliderToScale(0)).toBe(CLIP_SCALE_MIN);
    expect(sliderToScale(SCALE_SLIDER_MAX)).toBe(CLIP_SCALE_MAX);
    expect(sliderToScale(SCALE_SLIDER_MAX / 2 + 4)).toBe(1);
    expect(sliderToScale(750)).toBeCloseTo(10, 3);
    expect(sliderToScale(-5)).toBe(CLIP_SCALE_MIN);
  });

  it("keeps a dragged axis mirrored", () => {
    expect(withSignOf(2, -1)).toBe(-2);
    expect(withSignOf(2, 1)).toBe(2);
  });
});

describe("scaleWith (aspect lock)", () => {
  it("changes only the edited axis when unlocked", () => {
    expect(scaleWith({ x: 1, y: 2 }, "x", 3, false)).toEqual({ x: 3, y: 2 });
    expect(scaleWith({ x: 1, y: 2 }, "y", 0.5, false)).toEqual({ x: 1, y: 0.5 });
  });

  it("drives both axes when locked, keeping their ratio and mirroring", () => {
    expect(scaleWith({ x: 1, y: 1 }, "x", 2, true)).toEqual({ x: 2, y: 2 });
    expect(scaleWith({ x: -1, y: 1 }, "x", -1.5, true)).toEqual({ x: -1.5, y: 1.5 });
    expect(scaleWith({ x: 2, y: 1 }, "x", 4, true)).toEqual({ x: 4, y: 2 });
    expect(scaleWith({ x: 2, y: 1 }, "y", 3, true)).toEqual({ x: 6, y: 3 });
  });

  it("clamps the other axis into the model's range", () => {
    expect(scaleWith({ x: 1, y: 10 }, "x", 50, true)).toEqual({ x: 50, y: CLIP_SCALE_MAX });
    expect(scaleWith({ x: 1, y: -0.1 }, "x", 0.05, true)).toEqual({ x: 0.05, y: -CLIP_SCALE_MIN });
    expect(scaleWith({ x: 1, y: 1 }, "x", 500, true)).toEqual({ x: CLIP_SCALE_MAX, y: CLIP_SCALE_MAX });
  });

  it("treats a non-finite (null) axis as 1", () => {
    expect(scaleWith({ x: null, y: null }, "x", 2, true)).toEqual({ x: 2, y: 2 });
  });
});

describe("rotate90", () => {
  it("adds 90° and wraps by whole turns past 360°", () => {
    expect(rotate90(0)).toBe(90);
    expect(rotate90(270)).toBe(360);
    expect(rotate90(300)).toBe(30);
    expect(rotate90(-90)).toBe(0);
    expect(rotate90(-400)).toBe(-310);
    expect(rotate90(1000)).toBe(10);
  });
});

describe("opacity and blur in percent", () => {
  it("clamps to 0 ..= 100 %", () => {
    expect(parseOpacity("50")).toBe(0.5);
    expect(parseOpacity("150 %")).toBe(1);
    expect(parseOpacity("-5")).toBe(0);
    expect(parseOpacity("x1")).toBeNull();
    expect(formatOpacity(Math.fround(0.3))).toBe("30");
    expect(parseBlur("25")).toBe(0.25);
    expect(parseBlur("500")).toBe(1);
  });
});

describe("crop", () => {
  it("clamps a typed inset so the crop stays valid with 1 % left visible", () => {
    const crop = { left: 0.3, top: 0, right: 0, bottom: 0.2 };
    expect(cropWith(crop, "right", 20)).toEqual({ ...crop, right: 0.2 });
    expect(cropWith(crop, "right", 90).right).toBeCloseTo(0.69, 9);
    expect(cropWith(crop, "top", 100).top).toBeCloseTo(0.79, 9);
    expect(cropWith(crop, "left", -10).left).toBe(0);
    expect(isValidCrop(cropWith(crop, "right", 100))).toBe(true);
    expect(formatCropInset(0.125)).toBe("12.5");
  });

  it("knows the model's validity rule", () => {
    expect(isValidCrop(NO_CROP)).toBe(true);
    expect(isValidCrop({ left: 0.5, top: 0, right: 0.5, bottom: 0 })).toBe(false);
    expect(isValidCrop({ left: 0, top: 0.6, right: 0, bottom: 0.5 })).toBe(false);
    expect(isValidCrop({ left: -0.1, top: 0, right: 0, bottom: 0 })).toBe(false);
  });

  it("computes centred ratio presets from a landscape source", () => {
    expect(cropForRatio(null, 1920, 1080)).toEqual(NO_CROP);
    expect(cropForRatio(16 / 9, 1920, 1080)).toEqual(NO_CROP);
    const square = cropForRatio(1, 1920, 1080);
    expect(square.top).toBe(0);
    expect(square.left).toBeCloseTo(0.21875, 9);
    expect(square.right).toBe(square.left);
    // The visible part is 1080 × 1080 source pixels.
    expect(1920 * (1 - (square.left ?? 0) - (square.right ?? 0))).toBeCloseTo(1080, 6);
    const portrait = cropForRatio(9 / 16, 1920, 1080);
    expect(1920 * (1 - 2 * (portrait.left ?? 0))).toBeCloseTo(1080 * (9 / 16), 6);
  });

  it("computes centred ratio presets from a portrait source", () => {
    const wide = cropForRatio(16 / 9, 1080, 1920);
    expect(wide.left).toBe(0);
    expect(wide.right).toBe(0);
    // The visible part is 1080 × 607.5 source pixels.
    expect(1920 * (1 - (wide.top ?? 0) - (wide.bottom ?? 0))).toBeCloseTo(607.5, 6);
    const classic = cropForRatio(4 / 3, 1080, 1920);
    expect(1920 * (1 - 2 * (classic.top ?? 0))).toBeCloseTo(810, 6);
    expect(cropForRatio(9 / 16, 1080, 1920)).toEqual(NO_CROP);
  });

  it("gives valid insets for every preset and source shape", () => {
    for (const [w, h] of [
      [1920, 1080],
      [1080, 1920],
      [1000, 1000],
      [640, 480],
      [4000, 100],
    ] as const) {
      for (const ratio of [16 / 9, 9 / 16, 1, 4 / 3]) {
        expect(isValidCrop(cropForRatio(ratio, w, h))).toBe(true);
      }
    }
    expect(cropForRatio(1, 0, 0)).toEqual(NO_CROP);
  });

  it("recognises the preset a crop matches", () => {
    expect(activeCropPreset(NO_CROP, 1920, 1080)).toBe("free");
    expect(activeCropPreset(cropForRatio(1, 1920, 1080), 1920, 1080)).toBe("1:1");
    expect(activeCropPreset(cropForRatio(9 / 16, 1080, 1920 * 2), 1080, 1920 * 2)).toBe("9:16");
    // f32 storage of the insets still matches.
    const stored = cropForRatio(4 / 3, 1920, 1080);
    const f32 = { ...stored, left: Math.fround(stored.left ?? 0), right: Math.fround(stored.right ?? 0) };
    expect(activeCropPreset(f32, 1920, 1080)).toBe("4:3");
    expect(activeCropPreset({ left: 0.1, top: 0, right: 0, bottom: 0 }, 1920, 1080)).toBeNull();
  });
});

describe("isOffDefault", () => {
  it("is false for every key of the defaults", () => {
    expect(VISUAL_KEYS.filter((key) => isOffDefault(DEFAULT_VISUAL, key))).toEqual([]);
  });

  it("reports changed values and keyframes", () => {
    const visual = {
      ...DEFAULT_VISUAL,
      position: { value: { x: 0.1, y: 0 } },
      opacity: { value: 1, keyframes: [{ time: 0, value: 1, easing: "linear" as const }] },
      flip: { horizontal: false, vertical: true },
      fit: "fill" as const,
    };
    expect(VISUAL_KEYS.filter((key) => isOffDefault(visual, key))).toEqual([
      "position",
      "opacity",
      "flip",
      "fit",
    ]);
  });
});

describe("background colour", () => {
  it("converts between #rrggbbaa and the native input's #rrggbb", () => {
    expect(colorToInput("#FF8000ff")).toBe("#ff8000");
    expect(colorToInput("bad")).toBe("#000000");
    expect(colorFromInput("#00ff00", "#11223380")).toBe("#00ff0080");
    expect(colorFromInput("#00FF00", "oops")).toBe("#00ff00ff");
  });

  it("parses typed colours", () => {
    expect(parseColor("#abc")).toBe("#aabbccff");
    expect(parseColor("FF0000")).toBe("#ff0000ff");
    expect(parseColor(" #11223344 ")).toBe("#11223344");
    expect(parseColor("#12345")).toBeNull();
    expect(parseColor("red")).toBeNull();
  });

  it("shows the alpha only when it is not opaque", () => {
    expect(formatColor("#ff0000ff")).toBe("#ff0000");
    expect(formatColor("#ff000080")).toBe("#ff000080");
  });
});
