import { describe, expect, it } from "vitest";

import { boxFromDrag, isBigEnough, MIN_BOX_SIDE, normalizeRegion, type ScreenRegion } from "./regionDraw";

// A 200 x 100 px source at (100, 50), upright.
const upright: ScreenRegion = {
  clip: "c",
  origin: { x: 100, y: 50 },
  u: { x: 200, y: 0 },
  v: { x: 0, y: 100 },
};
// The same source turned 90° clockwise and flipped horizontally: u runs down, v runs left.
const turned: ScreenRegion = {
  clip: "c",
  origin: { x: 300, y: 50 },
  u: { x: 0, y: 200 },
  v: { x: -100, y: 0 },
};

const rounded = (box: ReturnType<typeof boxFromDrag>) =>
  box && {
    center: { x: +(box.center.x ?? 0).toFixed(4), y: +(box.center.y ?? 0).toFixed(4) },
    size: { x: +(box.size.x ?? 0).toFixed(4), y: +(box.size.y ?? 0).toFixed(4) },
  };

describe("boxFromDrag", () => {
  it("maps a drag to a box in source UV, either direction", () => {
    const box = { center: { x: 0.25, y: 0.5 }, size: { x: 0.3, y: 0.6 } };
    expect(rounded(boxFromDrag(upright, { x: 120, y: 70 }, { x: 180, y: 130 }, false, 2))).toEqual(box);
    expect(rounded(boxFromDrag(upright, { x: 180, y: 130 }, { x: 120, y: 70 }, false, 2))).toEqual(box);
  });

  it("inverts a rotated and flipped mapping", () => {
    // Window (280, 70) is u = 0.1, v = 0.2; (240, 130) is u = 0.4, v = 0.6.
    expect(rounded(boxFromDrag(turned, { x: 280, y: 70 }, { x: 240, y: 130 }, false, 2))).toEqual({
      center: { x: 0.25, y: 0.4 },
      size: { x: 0.3, y: 0.4 },
    });
  });

  it("clamps the box to the picture", () => {
    expect(rounded(boxFromDrag(upright, { x: 0, y: 0 }, { x: 200, y: 100 }, false, 2))).toEqual({
      center: { x: 0.25, y: 0.25 },
      size: { x: 0.5, y: 0.5 },
    });
  });

  it("draws a square in source pixels with Shift, kept inside the picture", () => {
    // 2:1 source: 0.2 of the width is 0.4 of the height; the longer extent wins.
    expect(rounded(boxFromDrag(upright, { x: 100, y: 50 }, { x: 140, y: 60 }, true, 2))).toEqual({
      center: { x: 0.1, y: 0.2 },
      size: { x: 0.2, y: 0.4 },
    });
    // Towards the bottom right from (0.9, 0.5): only 0.1 of the width (0.2 heights) is left.
    expect(rounded(boxFromDrag(upright, { x: 280, y: 100 }, { x: 300, y: 200 }, true, 2))).toEqual({
      center: { x: 0.95, y: 0.6 },
      size: { x: 0.1, y: 0.2 },
    });
  });

  it("gives nothing for a degenerate mapping", () => {
    const flat = { ...upright, v: { x: 0, y: 0 } };
    expect(boxFromDrag(flat, { x: 0, y: 0 }, { x: 10, y: 10 }, false, 1)).toBeNull();
  });
});

describe("isBigEnough", () => {
  it("needs 2 % of the picture on each side", () => {
    expect(isBigEnough({ center: { x: 0.5, y: 0.5 }, size: { x: MIN_BOX_SIDE, y: 0.5 } })).toBe(true);
    expect(isBigEnough({ center: { x: 0.5, y: 0.5 }, size: { x: 0.5, y: 0.019 } })).toBe(false);
  });
});

describe("normalizeRegion", () => {
  it("drops a mapping with a non-finite coordinate", () => {
    const raw = { clip: "c", origin: { x: 1, y: 2 }, uAxis: { x: 3, y: 0 }, vAxis: { x: 0, y: 4 } };
    expect(normalizeRegion(raw)).toEqual({
      clip: "c",
      origin: { x: 1, y: 2 },
      u: { x: 3, y: 0 },
      v: { x: 0, y: 4 },
    });
    expect(normalizeRegion({ ...raw, vAxis: { x: null, y: 4 } })).toBeNull();
    expect(normalizeRegion(null)).toBeNull();
  });
});
