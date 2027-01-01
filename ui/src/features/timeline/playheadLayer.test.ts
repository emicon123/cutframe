import { describe, expect, it } from "vitest";

import { advanceMotion, rootCurves, sparkDistances, STILL } from "./playheadLayer";

const run = (motion: typeof STILL, rate: number, ms: number) => {
  for (let i = 0; i < ms / 10; i++) motion = advanceMotion(motion, rate, 10);
  return motion;
};

describe("the playhead's motion", () => {
  it("comes up while playing and settles to a standstill after a pause", () => {
    const playing = run(STILL, 1, 1000);
    expect(playing.energy).toBe(1);
    expect(run(playing, 0, 200).energy).toBeGreaterThan(0);
    expect(run(playing, 0, 1000).energy).toBe(0);
  });

  it("sends the sparks the other way in reverse", () => {
    expect(run(STILL, 1, 100).travel).toBeGreaterThan(0);
    expect(run(STILL, -2, 100).travel).toBeLessThan(0);
  });

  it("takes a late frame as a short one", () => {
    expect(advanceMotion(STILL, 1, 60_000)).toEqual(advanceMotion(STILL, 1, 100));
  });
});

describe("sparkDistances", () => {
  it("keeps the sparks evenly spaced on their way, in both directions", () => {
    for (const travel of [0, 1234.5, -987.6]) {
      const sorted = sparkDistances(travel, 400).sort((a, b) => a - b);
      const way = 150 + 400 + 64;
      expect(sorted).toHaveLength(3);
      expect(sorted[0]).toBeGreaterThanOrEqual(0);
      expect(sorted[2]).toBeLessThan(way);
      expect((sorted[1] ?? 0) - (sorted[0] ?? 0)).toBeCloseTo(way / 3);
    }
  });
});

describe("rootCurves", () => {
  const feet = (motion: typeof STILL) => rootCurves(100, 400, motion).map(({ points }) => points[3]);

  it("stand still without energy, whatever the clock says", () => {
    const still = [
      [40, 400],
      [68, 400],
      [160, 400],
      [132, 400],
    ];
    expect(feet(STILL)).toEqual(still);
    expect(feet({ energy: 0, seconds: 12.3, travel: 500 })).toEqual(still);
  });

  it("sway at the feet and stay on the line at the top", () => {
    const motion = { energy: 1, seconds: 0.4, travel: 0 };
    expect(feet(motion)).not.toEqual(feet(STILL));
    for (const { points } of rootCurves(100, 400, motion)) expect(points[0][0]).toBe(100);
  });
});
