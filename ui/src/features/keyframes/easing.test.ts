import { describe, expect, it } from "vitest";

import { nudgeBezier } from "./BezierEditor";
import {
  bezierOf,
  clampBezier,
  curvePath,
  EASING_PRESETS,
  easingFromBezier,
  easingKind,
  fromGraph,
  GRAPH_Y_MAX,
  GRAPH_Y_MIN,
  PRESET_BEZIER,
  sameEasing,
  sharedEasing,
  toGraph,
} from "./easing";

describe("easing presets (F2.59)", () => {
  it("lists linear, ease in, ease out, ease in-out and hold, as the model's names", () => {
    expect(EASING_PRESETS).toEqual(["linear", "easeIn", "easeOut", "easeInOut", "hold"]);
  });

  it("draws the named curves with the CSS constants Rust uses", () => {
    expect(bezierOf("easeIn")).toEqual({ x1: 0.42, y1: 0, x2: 1, y2: 1 });
    expect(bezierOf("easeOut")).toEqual({ x1: 0, y1: 0, x2: 0.58, y2: 1 });
    expect(bezierOf("easeInOut")).toEqual({ x1: 0.42, y1: 0, x2: 0.58, y2: 1 });
    expect(bezierOf("linear")).toEqual({ x1: 0, y1: 0, x2: 1, y2: 1 });
    expect(bezierOf("hold")).toBeNull();
    expect(bezierOf({ bezier: { x1: 0.1, y1: null, x2: 0.9, y2: 1.2 } })).toEqual({
      x1: 0.1,
      y1: 0,
      x2: 0.9,
      y2: 1.2,
    });
  });

  it("tells presets from custom curves", () => {
    expect(easingKind("hold")).toBe("hold");
    expect(easingKind({ bezier: { x1: 0, y1: 0, x2: 1, y2: 1 } })).toBe("custom");
  });

  it("finds the easing shared by a set of keyframes", () => {
    const custom = { bezier: { x1: 0.2, y1: 0.1, x2: 0.3, y2: 1 } };
    expect(sharedEasing(["easeIn", "easeIn"])).toBe("easeIn");
    expect(sharedEasing(["easeIn", "hold"])).toBeNull();
    expect(sharedEasing([custom, { bezier: { ...custom.bezier } }])).toEqual(custom);
    expect(sharedEasing([])).toBeNull();
    expect(sameEasing(custom, "linear")).toBe(false);
  });
});

describe("custom curve (F2.60)", () => {
  it("clamps x into 0..=1 and y into the graph, rounded to three decimals", () => {
    expect(clampBezier({ x1: -0.2, y1: 3, x2: 1.4, y2: -2 })).toEqual({
      x1: 0,
      y1: GRAPH_Y_MAX,
      x2: 1,
      y2: GRAPH_Y_MIN,
    });
    expect(clampBezier({ x1: 0.12345, y1: 0.5, x2: 0.5, y2: 0.99999 })).toEqual({
      x1: 0.123,
      y1: 0.5,
      x2: 0.5,
      y2: 1,
    });
    // The graph stays inside what the model accepts (y in -1..=2).
    expect(GRAPH_Y_MIN).toBeGreaterThanOrEqual(-1);
    expect(GRAPH_Y_MAX).toBeLessThanOrEqual(2);
  });

  it("produces `{ bezier }`, or the named curve when the points are exactly one", () => {
    expect(easingFromBezier({ x1: 0.3, y1: 1.2, x2: 0.7, y2: -0.1 })).toEqual({
      bezier: { x1: 0.3, y1: 1.2, x2: 0.7, y2: -0.1 },
    });
    expect(easingFromBezier(PRESET_BEZIER.easeInOut)).toBe("easeInOut");
    // Clamped first: an x below 0 is 0, which makes this the linear curve.
    expect(easingFromBezier({ x1: -1, y1: 0, x2: 1, y2: 1 })).toBe("linear");
  });

  it("maps graph coordinates both ways and clamps a handle dragged out of the plot", () => {
    const box = { size: 100, pad: 10 };
    expect(toGraph(0, 0, box)).toEqual({ gx: 10, gy: 85 });
    expect(toGraph(1, 1, box)).toEqual({ gx: 110, gy: 35 });
    expect(fromGraph(60, 60, box)).toEqual({ x: 0.5, y: 0.5 });
    expect(fromGraph(-50, -500, box)).toEqual({ x: 0, y: GRAPH_Y_MAX });
    expect(fromGraph(500, 500, box)).toEqual({ x: 1, y: GRAPH_Y_MIN });
  });

  it("draws hold as a step and the others as a cubic", () => {
    const box = { size: 100, pad: 10 };
    expect(curvePath("hold", box)).toBe("M 10 85 H 110 V 35");
    expect(curvePath("linear", box)).toBe("M 10 85 C 10 85 110 35 110 35");
  });

  it("moves a focused control point with the arrow keys, clamped", () => {
    const linear = PRESET_BEZIER.linear;
    expect(nudgeBezier(linear, 1, "ArrowRight", false)).toEqual({ x1: 0.01, y1: 0, x2: 1, y2: 1 });
    expect(nudgeBezier(linear, 2, "ArrowUp", true)).toEqual({ x1: 0, y1: 0, x2: 1, y2: 1.1 });
    expect(nudgeBezier(linear, 2, "ArrowRight", false)).toEqual(linear);
    expect(nudgeBezier(linear, 1, "Enter", false)).toBeNull();
  });
});
