import { describe, expect, it } from "vitest";

import type { EffectInstanceView_Serialize } from "@/bindings";

import { canvasPointAt } from "./eyedropper";
import {
  hitMaskHandle,
  instanceOf,
  maskRotation,
  maskShape,
  maskSizeAt,
  maskSliders,
  movedMaskCenter,
  rotatedMask,
  type ScreenMask,
  uvAt,
} from "./mask";

const instance = (effect: string, params: Record<string, unknown> = {}): EffectInstanceView_Serialize =>
  ({
    id: `${effect}-1`,
    effect: { id: effect, version: 1 },
    enabled: true,
    mix: { value: 1, keyframes: [] },
    params: Object.fromEntries(Object.entries(params).map(([key, value]) => [key, { value, keyframes: [] }])),
    lut: null,
    region: null,
    missing: false,
  }) as EffectInstanceView_Serialize;

// A 2:1 source drawn upright over 200 x 100 window pixels at (100, 100); a mask at its centre,
// 0.4 x 0.6 source heights, rotated 90°: its width axis points down on screen.
const rotated: ScreenMask = {
  clip: "c",
  instance: "m",
  origin: { x: 100, y: 100 },
  u: { x: 200, y: 0 },
  v: { x: 0, y: 100 },
  aspect: 2,
  center: { x: 200, y: 150 },
  width: { x: 200, y: 170 },
  height: { x: 170, y: 150 },
  rotate: { x: 240, y: 150 },
};

describe("mask instances and shapes", () => {
  it("finds the clip's mask by package id and reads its shape", () => {
    const clip = { effects: [instance("adjust"), instance("mask", { shape: "heart" })] };
    expect(instanceOf(clip, "mask")?.id).toBe("mask-1");
    expect(instanceOf(clip, "chroma-key")).toBeNull();
    expect(maskShape(instance("mask"))).toBe("circle");
    expect(maskShape(instance("mask", { shape: "star" }))).toBe("star");
    expect(maskShape(instance("mask", { shape: "blob" }))).toBe("circle");
  });

  it("shows only the sliders a shape uses", () => {
    expect(maskSliders("linear")).toEqual(["rotation", "feather"]);
    expect(maskSliders("mirror")).toEqual(["height", "rotation", "feather"]);
    expect(maskSliders("rectangle")).toContain("roundness");
    expect(maskSliders("circle")).not.toContain("roundness");
  });
});

describe("mask handles", () => {
  it("maps window points back to source UV", () => {
    expect(uvAt(rotated, { x: 300, y: 200 })).toEqual({ x: 1, y: 1 });
    expect(uvAt({ origin: { x: 0, y: 0 }, u: { x: 1, y: 0 }, v: { x: 2, y: 0 } }, { x: 1, y: 1 })).toBeNull();
  });

  it("reads the rotation from the rotation handle", () => {
    expect(maskRotation(rotated)).toBe(90);
  });

  it("moves the centre by the pointer's travel", () => {
    const center = movedMaskCenter(rotated, { x: 210, y: 150 }, { x: 250, y: 175 });
    expect(center?.x).toBeCloseTo(0.7);
    expect(center?.y).toBeCloseTo(0.75);
  });

  it("sizes along the rotated axes, clamped", () => {
    // Width runs down the screen after a 90° turn: 30 px down is 0.3 source heights.
    expect(maskSizeAt(rotated, "width", { x: 200, y: 180 })).toBeCloseTo(0.6);
    expect(maskSizeAt(rotated, "height", { x: 140, y: 150 })).toBeCloseTo(1.2);
    expect(maskSizeAt(rotated, "width", { x: 200, y: 150 })).toBe(0.01);
    expect(maskSizeAt(rotated, "width", { x: 200, y: 900 })).toBe(4);
  });

  it("rotates around the centre, Shift in 15° steps", () => {
    expect(rotatedMask(rotated, 90, { x: 240, y: 150 }, { x: 200, y: 190 }, false)).toBeCloseTo(180);
    expect(rotatedMask(rotated, 0, { x: 240, y: 150 }, { x: 240, y: 158 }, true)).toBe(15);
  });

  it("hits the rotation handle first, then the size handles and the centre", () => {
    expect(hitMaskHandle(rotated, { x: 238, y: 151 }, 8)).toBe("rotate");
    expect(hitMaskHandle(rotated, { x: 200, y: 168 }, 8)).toBe("width");
    expect(hitMaskHandle(rotated, { x: 172, y: 150 }, 8)).toBe("height");
    expect(hitMaskHandle(rotated, { x: 201, y: 149 }, 8)).toBe("center");
    expect(hitMaskHandle(rotated, { x: 120, y: 120 }, 8)).toBeNull();
  });
});

describe("colour picker", () => {
  it("maps the window point to a canvas pixel, nothing outside the canvas", () => {
    const rect = { x: 10, y: 20, width: 960, height: 540 };
    const canvas = { width: 1920, height: 1080 };
    expect(canvasPointAt({ x: 10, y: 20 }, rect, canvas)).toEqual({ x: 0, y: 0 });
    expect(canvasPointAt({ x: 490, y: 290 }, rect, canvas)).toEqual({ x: 960, y: 540 });
    expect(canvasPointAt({ x: 5, y: 290 }, rect, canvas)).toBeNull();
  });
});
