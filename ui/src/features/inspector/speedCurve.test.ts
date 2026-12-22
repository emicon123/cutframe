import { describe, expect, it } from "vitest";

import type { CurvePoint } from "@/bindings";

import {
  averageSpeed,
  clipFraction,
  CURVE_MAX_POINTS,
  curveSpeedAt,
  draggedSpeed,
  flatCurve,
  insertPoint,
  levelToSpeed,
  movePoint,
  nudgePoint,
  removePoint,
  sameCurve,
  speedCurvePath,
  speedToLevel,
  widestGap,
} from "./speedCurve";

const curve: CurvePoint[] = [
  { x: 0, speed: 100 },
  { x: 4000, speed: 300 },
  { x: 10_000, speed: 50 },
];

describe("the speed axis", () => {
  it("is logarithmic from 0.1× to 10× with 1× in the middle", () => {
    expect([10, 100, 1000].map(speedToLevel)).toEqual([0, 0.5, 1]);
    for (const speed of [10, 25, 100, 333, 1000]) expect(levelToSpeed(speedToLevel(speed))).toBe(speed);
    expect([levelToSpeed(-1), levelToSpeed(2)]).toEqual([10, 1000]);
  });

  it("snaps a dragged point to 1× near it", () => {
    expect(draggedSpeed(0.515)).toBe(100);
    expect(draggedSpeed(0.53)).toBeGreaterThan(100);
  });
});

describe("movePoint", () => {
  it("keeps a point at least 1 % from its neighbours and the speed in range", () => {
    expect(movePoint(curve, 1, 9990, 5000)[1]).toEqual({ x: 9900, speed: 1000 });
    expect(movePoint(curve, 1, -50, 1)[1]).toEqual({ x: 100, speed: 10 });
    expect(movePoint(curve, 1, 5000.4, 200.6)[1]).toEqual({ x: 5000, speed: 201 });
  });

  it("moves the end points only up and down", () => {
    expect(movePoint(curve, 0, 3000, 200)[0]).toEqual({ x: 0, speed: 200 });
    expect(movePoint(curve, 2, 3000, 200)[2]).toEqual({ x: 10_000, speed: 200 });
  });
});

describe("insertPoint and removePoint", () => {
  it("adds a point at the given speed, or on the curve", () => {
    expect(insertPoint(curve, 2000, 500)).toEqual({
      points: [curve[0], { x: 2000, speed: 500 }, curve[1], curve[2]],
      index: 1,
    });
    expect(insertPoint(curve, 2000)?.points[1]).toEqual({ x: 2000, speed: 200 });
  });

  it("moves it into the room between its neighbours", () => {
    expect(insertPoint(curve, 0, 100)?.points[1]?.x).toBe(100);
    expect(insertPoint(curve, 10_000, 100)?.points[2]?.x).toBe(9900);
    expect(insertPoint(curve, 4000, 100)?.points[1]?.x).toBe(3900);
  });

  it("adds nothing without room or past 16 points", () => {
    const tight = [
      { x: 0, speed: 100 },
      { x: 150, speed: 100 },
      { x: 10_000, speed: 100 },
    ];
    expect(insertPoint(tight, 80)).toBeNull();
    let full = flatCurve(100);
    while (full.length < CURVE_MAX_POINTS) full = insertPoint(full, widestGap(full))?.points ?? [];
    expect(full).toHaveLength(CURVE_MAX_POINTS);
    expect(insertPoint(full, widestGap(full))).toBeNull();
  });

  it("removes inner points only", () => {
    expect(removePoint(curve, 1)).toEqual([curve[0], curve[2]]);
    expect(removePoint(curve, 0)).toBeNull();
    expect(removePoint(curve, 2)).toBeNull();
  });
});

describe("nudgePoint", () => {
  it("steps in time and speed, finer with Shift", () => {
    expect(nudgePoint(curve, 1, "ArrowRight", false)?.[1]).toEqual({ x: 4100, speed: 300 });
    expect(nudgePoint(curve, 1, "ArrowLeft", true)?.[1]).toEqual({ x: 3990, speed: 300 });
    expect(nudgePoint(curve, 1, "ArrowUp", false)?.[1]).toEqual({ x: 4000, speed: 329 });
    expect(nudgePoint(curve, 1, "Home", false)?.[1]?.speed).toBe(10);
    expect(nudgePoint(curve, 1, "End", false)?.[1]?.speed).toBe(1000);
    expect(nudgePoint(curve, 1, "a", false)).toBeNull();
  });

  it("stops at 1× and never gets stuck on a rounded step", () => {
    const at = (speed: number, key: string, fine = false) =>
      nudgePoint(flatCurve(speed), 0, key, fine)?.[0]?.speed;
    expect(at(97, "ArrowUp")).toBe(100);
    expect(at(103, "ArrowDown")).toBe(100);
    expect(at(100, "ArrowUp")).toBeGreaterThan(100);
    expect(at(10, "ArrowUp", true)).toBe(11);
    expect(at(10, "ArrowDown")).toBe(10);
  });
});

describe("helpers", () => {
  it("evaluates and compares curves", () => {
    expect([0, 2000, 7000, 10_000].map((x) => curveSpeedAt(curve, x))).toEqual([100, 200, 175, 50]);
    expect(sameCurve(curve, [...curve])).toBe(true);
    expect(sameCurve(curve, movePoint(curve, 1, 4000, 301))).toBe(false);
    expect(flatCurve(5000)[0]?.speed).toBe(1000);
  });

  it("draws flat parts as one line and bends the others on the log axis", () => {
    expect(speedCurvePath(flatCurve(100), 100, 100)).toBe("M 0.00 50.00 L 100.00 50.00");
    expect(speedCurvePath(curve, 100, 100).split("L")).toHaveLength(25);
  });

  it("finds the playhead inside the clip only", () => {
    const clip = { start: 100, duration: 200 };
    expect([99, 100, 200, 300].map((time) => clipFraction(clip, time))).toEqual([null, 0, 0.5, null]);
  });

  it("averages the speed from the used source and the length", () => {
    const source = { kind: "media", media: "v", sourceIn: 100, speed: 100, reverse: false } as const;
    expect(averageSpeed({ source, sourceEnd: 600, duration: 200 })).toBe(250);
    expect(
      averageSpeed({ source: { kind: "color", color: "#000000ff" }, sourceEnd: null, duration: 200 }),
    ).toBe(100);
  });
});
