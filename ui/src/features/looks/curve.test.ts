import { describe, expect, it } from "vitest";

import type { CurveDomain } from "@/bindings";

import cases from "../../../../crates/app-core/tests/fixtures/curve-samples.json";
import {
  type ControlPoint,
  CURVE_MAX_POINTS,
  curvePath,
  dragPoint,
  insertPoint,
  isFixedPoint,
  movePoint,
  nudgePoint,
  removePoint,
  sampleCurve,
  shownPoints,
  storedPoints,
  widestGap,
} from "./curve";

const S_CURVE: ControlPoint[] = [
  { x: 0, y: 0 },
  { x: 0.25, y: 0.1 },
  { x: 0.75, y: 0.9 },
  { x: 1, y: 1 },
];

describe("sampleCurve", () => {
  it("draws what Rust renders", () => {
    for (const { domain, points, samples } of cases) {
      samples.forEach((expected, i) => {
        const y = sampleCurve(domain as CurveDomain, points, i / (samples.length - 1));
        expect(y, `${domain} ${JSON.stringify(points)} at ${i}`).toBeCloseTo(expected, 4);
      });
    }
  });

  it("makes a path through every point", () => {
    const path = curvePath("tone", S_CURVE, 100);
    expect(path.startsWith("M 0.00 100.00 L")).toBe(true);
    expect(path).toContain("25.00 90.00");
    expect(path.endsWith("100.00 0.00")).toBe(true);
  });
});

describe("neutral curves", () => {
  it("show points and store none", () => {
    for (const domain of ["tone", "hue", "luma"] as const) {
      const shown = shownPoints(domain, undefined);
      expect(shown.length).toBeGreaterThanOrEqual(2);
      expect(shownPoints(domain, [])).toBe(shown);
      expect(storedPoints(domain, shown)).toEqual([]);
    }
    expect(shownPoints("tone", S_CURVE)).toEqual(S_CURVE);
    expect(storedPoints("tone", S_CURVE)).toEqual(S_CURVE);
  });
});

describe("editing points", () => {
  it("keeps a point between its neighbours and in the square", () => {
    expect(movePoint("tone", S_CURVE, 1, 0.9, 2)[1]).toEqual({ x: 0.74, y: 1 });
    expect(movePoint("tone", S_CURVE, 0, -1, 0.2)[0]).toEqual({ x: 0, y: 0.2 });
    expect(movePoint("tone", S_CURVE, 3, 0.8, 1)[3]).toEqual({ x: 0.8, y: 1 });
  });

  it("keeps a hue point away from the one across the wrap", () => {
    const hue = [
      { x: 0.005, y: 0.5 },
      { x: 0.5, y: 0.8 },
    ];
    expect(movePoint("hue", hue, 1, 1, 0.8)[1]?.x).toBe(0.995);
    expect(insertPoint("hue", hue, 0.999)).toBeNull();
    expect(insertPoint("luma", hue, 0.999)?.index).toBe(2);
  });

  it("snaps a dragged hue point to no change, not a tone point", () => {
    const hue = shownPoints("hue", undefined);
    expect(dragPoint("hue", hue, 2, 0.4, 0.512)[2]).toEqual({ x: 0.4, y: 0.5 });
    expect(dragPoint("hue", hue, 2, 0.4, 0.53)[2]).toEqual({ x: 0.4, y: 0.53 });
    expect(dragPoint("tone", S_CURVE, 1, 0.3, 0.512)[1]).toEqual({ x: 0.3, y: 0.512 });
  });

  it("adds a point on the curve or where asked", () => {
    const added = insertPoint("tone", S_CURVE, 0.5);
    expect(added?.index).toBe(2);
    expect(added?.points[2]).toEqual({ x: 0.5, y: 0.5 });
    expect(insertPoint("tone", S_CURVE, 0.5, 0.7)?.points[2]).toEqual({ x: 0.5, y: 0.7 });
    expect(insertPoint("tone", S_CURVE, 0.255)).toBeNull();
    const full = Array.from({ length: CURVE_MAX_POINTS }, (_, i) => ({ x: i / 20, y: 0.5 }));
    expect(insertPoint("luma", full, 0.9)).toBeNull();
    expect(widestGap(S_CURVE)).toBe(0.5);
  });

  it("removes inner points, and any hue point down to two", () => {
    expect(removePoint("tone", S_CURVE, 1)).toHaveLength(3);
    expect(removePoint("tone", S_CURVE, 0)).toBeNull();
    expect(isFixedPoint("hue", S_CURVE, 0)).toBe(false);
    expect(removePoint("hue", S_CURVE, 0)).toHaveLength(3);
    expect(removePoint("hue", S_CURVE.slice(0, 2), 0)).toBeNull();
  });

  it("moves with the keys, finer with Shift", () => {
    const moved = (key: string, fine = false) => nudgePoint("tone", S_CURVE, 1, key, fine)?.[1];
    expect(moved("ArrowUp")).toEqual({ x: 0.25, y: 0.12 });
    expect(moved("ArrowDown", true)).toEqual({ x: 0.25, y: 0.098 });
    expect(moved("ArrowLeft")).toEqual({ x: 0.23, y: 0.1 });
    expect(moved("ArrowRight")).toEqual({ x: 0.27, y: 0.1 });
    expect(moved("Home")).toEqual({ x: 0.25, y: 0 });
    expect(moved("End")).toEqual({ x: 0.25, y: 1 });
    expect(nudgePoint("tone", S_CURVE, 1, "a", false)).toBeNull();
    expect(nudgePoint("tone", S_CURVE, 9, "End", false)).toBeNull();
  });
});
