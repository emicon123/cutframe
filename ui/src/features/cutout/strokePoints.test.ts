import { describe, expect, it } from "vitest";

import { extendStroke, MAX_STROKE_MARKS, MAX_STROKE_POINTS, strokePoints } from "./strokePoints";

const rounded = (points: { x: number; y: number }[]) =>
  points.map(({ x, y }) => [Math.round(x * 1e4) / 1e4, Math.round(y * 1e4) / 1e4]);

describe("strokePoints", () => {
  it("spreads eight marks evenly along the line, whatever the pointer's speed was", () => {
    // Slow at the start (many points), then one long jump.
    const slow = Array.from({ length: 50 }, (_, i) => ({ x: 0.1 + i * 0.001, y: 0.5 }));
    const marks = strokePoints([...slow, { x: 0.8, y: 0.5 }]);
    expect(rounded(marks).map(([x]) => x)).toEqual([0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8]);
  });

  it("follows the corners of the line", () => {
    const marks = strokePoints(
      [
        { x: 0.2, y: 0.2 },
        { x: 0.6, y: 0.2 },
        { x: 0.6, y: 0.6 },
      ],
      3,
    );
    expect(rounded(marks)).toEqual([
      [0.2, 0.2],
      [0.6, 0.2],
      [0.6, 0.6],
    ]);
  });

  it("gives one mark for a click and few for a short stroke", () => {
    const at = { x: 0.3, y: 0.4 };
    expect(strokePoints([at])).toEqual([at]);
    expect(strokePoints([at, at, at])).toEqual([at]);
    expect(strokePoints([at, { x: 0.35, y: 0.4 }])).toHaveLength(3);
    expect(strokePoints([at, { x: 0.99, y: 0.9 }])).toHaveLength(MAX_STROKE_MARKS);
  });

  it("leaves out what was painted beside the picture", () => {
    const outside = { x: 1.2, y: 0.5 };
    expect(strokePoints([outside])).toEqual([]);
    expect(strokePoints([])).toEqual([]);
    expect(strokePoints([{ x: 0.5, y: 0.5 }, outside])).toEqual([{ x: 0.5, y: 0.5 }]);
  });
});

describe("extendStroke", () => {
  it("never grows past what the engine draws and keeps the newest point", () => {
    let stroke: { x: number; y: number }[] = [];
    for (let i = 0; i < 3 * MAX_STROKE_POINTS; i++) stroke = extendStroke(stroke, { x: i, y: 0 });
    expect(stroke.length).toBeLessThanOrEqual(MAX_STROKE_POINTS);
    expect(stroke[0]).toEqual({ x: 0, y: 0 });
    expect(stroke.at(-1)).toEqual({ x: 3 * MAX_STROKE_POINTS - 1, y: 0 });
  });
});
