import { describe, expect, it } from "vitest";

import type { RenderCacheRange, RenderCacheState } from "@/bindings";

import { cacheBars, cacheStateAt, drawCacheStrip } from "./cacheStrip";
import { recordingContext } from "./testLongTimeline";

const range = (start: number, end: number, state: RenderCacheState = "needed"): RenderCacheRange => ({
  start,
  end,
  state,
});
const VIEW = { scroll: 1000, flicksPerPixel: 10 };

describe("cacheBars", () => {
  it("maps ranges to pixels", () => {
    expect(cacheBars([range(1100, 1300), range(1300, 1500, "ready")], VIEW, 100)).toEqual([
      { x: 10, width: 20, state: "needed" },
      { x: 30, width: 20, state: "ready" },
    ]);
  });

  it("leaves out ranges beside the view and cuts those that reach out of it", () => {
    const ranges = [range(0, 1000), range(500, 1100), range(1900, 5000, "ready"), range(6000, 7000)];
    expect(cacheBars(ranges, VIEW, 100)).toEqual([
      { x: 0, width: 10, state: "needed" },
      { x: 90, width: 10, state: "ready" },
    ]);
    expect(cacheBars([range(2000, 2100)], VIEW, 100)).toEqual([]);
  });

  it("keeps short ranges visible when zoomed out", () => {
    expect(cacheBars([range(1101, 1102)], VIEW, 100)).toEqual([{ x: 10, width: 2, state: "needed" }]);
  });

  it("joins neighbours at fractional pixels without a gap", () => {
    const [a, b] = cacheBars([range(1103, 1257), range(1257, 1399, "ready")], VIEW, 100);
    expect((a?.x ?? 0) + (a?.width ?? 0)).toBe(b?.x);
  });
});

describe("cacheStateAt", () => {
  it("finds the bar drawn at a pixel", () => {
    const ranges = [range(1100, 1300), range(1300, 1500, "ready")];
    expect(cacheStateAt(ranges, VIEW, 100, 9)).toBeNull();
    expect(cacheStateAt(ranges, VIEW, 100, 29)).toBe("needed");
    expect(cacheStateAt(ranges, VIEW, 100, 30)).toBe("ready");
    expect(cacheStateAt(ranges, VIEW, 100, 50)).toBeNull();
  });
});

describe("drawCacheStrip", () => {
  const colors = { needed: "orange", rendering: "blue", ready: "green" };
  const draw = (stale: boolean, ranges = [range(1100, 1300), range(1400, 1500, "rendering")]) => {
    const log: string[] = [];
    drawCacheStrip(recordingContext(log), { ranges, stale }, VIEW, 100, colors);
    return log;
  };

  it("fills the last 3 px of the ruler in the colour of each state", () => {
    expect(draw(false)).toEqual([
      "globalAlpha=1",
      'fillStyle="orange"',
      "fillRect(10,25,20,3)",
      'fillStyle="blue"',
      "fillRect(40,25,10,3)",
      "globalAlpha=1",
    ]);
  });

  it("dims stale ranges to 40 % and restores the opacity", () => {
    const log = draw(true);
    expect(log[0]).toBe("globalAlpha=0.4");
    expect(log.at(-1)).toBe("globalAlpha=1");
  });

  it("draws nothing without ranges", () => {
    expect(draw(false, [])).toEqual([]);
  });
});
