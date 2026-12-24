import { describe, expect, it } from "vitest";

import { visibleRanges } from "./cutRanges";

describe("visibleRanges", () => {
  const viewport = { scroll: 100, flicksPerPixel: 10 };

  it("clips ranges to the lanes and drops the ones out of view", () => {
    const ranges = [
      { start: 0, end: 50 },
      { start: 50, end: 150 },
      { start: 300, end: 500 },
      { start: 1000, end: 1300 },
      { start: 2000, end: 2100 },
    ];
    expect(visibleRanges(ranges, viewport, 100)).toEqual([
      { x: 0, w: 5 },
      { x: 20, w: 20 },
      { x: 90, w: 10 },
    ]);
  });

  it("keeps a range visible when zoomed out", () => {
    expect(visibleRanges([{ start: 200, end: 201 }], viewport, 100)).toEqual([{ x: 10, w: 1 }]);
  });
});
