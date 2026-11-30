import { describe, expect, it } from "vitest";

import { nextMarkerTime } from "./markers";

const times = [10, 25, 60];

describe("nextMarkerTime", () => {
  it("finds the nearest marker on the requested side", () => {
    expect(nextMarkerTime(times, 20, 1)).toBe(25);
    expect(nextMarkerTime(times, 20, -1)).toBe(10);
    expect(nextMarkerTime(times, 0, 1)).toBe(10);
    expect(nextMarkerTime(times, 60, 1)).toBeNull();
    expect(nextMarkerTime(times, 10, -1)).toBeNull();
  });

  it("skips a marker exactly at the playhead, so a second press moves on", () => {
    expect(nextMarkerTime(times, 25, 1)).toBe(60);
    expect(nextMarkerTime(times, 25, -1)).toBe(10);
  });

  it("does not rely on the list being sorted", () => {
    expect(nextMarkerTime([60, 10, 25], 20, 1)).toBe(25);
  });

  it("returns null for an empty list", () => {
    expect(nextMarkerTime([], 5, 1)).toBeNull();
  });
});
