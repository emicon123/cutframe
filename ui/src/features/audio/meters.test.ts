import { describe, expect, it } from "vitest";

import {
  createMeters,
  decayChannel,
  decayReduction,
  feedChannel,
  feedReduction,
  FLOOR_DB,
  linearToDb,
  MASTER_LEFT,
  MASTER_RIGHT,
  meterFraction,
  type MeterChannel,
  NO_REDUCTION,
  reductionFraction,
  SILENT,
  trackMeterKey,
} from "./meters";

describe("meter math", () => {
  it("converts linear peaks to dB with a floor", () => {
    expect(linearToDb(1)).toBe(0);
    expect(linearToDb(0.5)).toBeCloseTo(-6.02, 2);
    expect(linearToDb(2)).toBeCloseTo(6.02, 2);
    expect(linearToDb(0)).toBe(FLOOR_DB);
    expect(linearToDb(null)).toBe(FLOOR_DB);
    expect(linearToDb(1e-9)).toBe(FLOOR_DB);
  });

  it("maps dB onto the meter, full above 0 dBFS", () => {
    expect(meterFraction(FLOOR_DB)).toBe(0);
    expect(meterFraction(-30)).toBe(0.5);
    expect(meterFraction(0)).toBe(1);
    expect(meterFraction(6)).toBe(1);
  });

  it("jumps up on a peak, raises the hold and latches clipping above full scale", () => {
    const a = feedChannel(SILENT, 0.5, 100);
    expect(a.level).toBeCloseTo(-6.02, 2);
    expect(a).toMatchObject({ holdAt: 100, clipped: false });
    const b = feedChannel(a, 0.25, 200);
    expect(b.level).toBeCloseTo(-6.02, 2);
    expect(b.holdAt).toBe(100);
    expect(feedChannel(b, 1.2, 300).clipped).toBe(true);
    expect(feedChannel({ ...b, clipped: true }, 0, 400).clipped).toBe(true);
  });

  it("falls at 24 dB/s, and holds the peak mark for 1 s before it falls too", () => {
    const start: MeterChannel = { level: -10, hold: -10, holdAt: 0, clipped: false };
    const half = decayChannel(start, 500, 500);
    expect(half.level).toBeCloseTo(-22);
    expect(half.hold).toBe(-10);
    const later = decayChannel({ ...half, level: -40 }, 1500, 500);
    expect(later.hold).toBeCloseTo(-22);
    expect(decayChannel({ level: -59, hold: -59, holdAt: 0, clipped: false }, 5000, 1000).level).toBe(
      FLOOR_DB,
    );
  });
});

describe("limiter reduction", () => {
  it("jumps up, holds for 1 s, then falls at 24 dB/s to none", () => {
    const a = feedReduction(NO_REDUCTION, 3, 100);
    expect(a).toEqual({ db: 3, heldAt: 100 });
    expect(feedReduction(a, 1, 200)).toBe(a);
    expect(feedReduction(a, null, 200)).toBe(a);
    expect(feedReduction(NO_REDUCTION, 0, 200)).toBe(NO_REDUCTION);
    expect(decayReduction(a, 900, 500)).toBe(a);
    expect(decayReduction(a, 1200, 62.5).db).toBeCloseTo(1.5);
    expect(decayReduction(a, 5000, 1000).db).toBe(0);
  });

  it("maps 0 … 12 dB onto the bar", () => {
    expect(reductionFraction(0)).toBe(0);
    expect(reductionFraction(6)).toBe(0.5);
    expect(reductionFraction(20)).toBe(1);
  });
});

describe("meters store", () => {
  const fakeFrames = () => {
    const queue: ((now: number) => void)[] = [];
    return {
      frame: {
        request: (callback: (now: number) => void) => queue.push(callback),
        cancel: () => undefined,
      },
      run: (now: number) => {
        const due = queue.splice(0);
        for (const callback of due) callback(now);
        return due.length;
      },
    };
  };
  const levels = (left: number, right: number, tracks: [string, number][] = [], reduction = 0) => ({
    master: { left, right },
    reduction,
    tracks: tracks.map(([track, peak]) => ({ track, peak })),
  });

  it("feeds subscribers, runs the fall-off loop while lit and stops when silent", () => {
    const frames = fakeFrames();
    const meters = createMeters(frames.frame);
    const seen: number[] = [];
    meters.subscribe(trackMeterKey("a"), (channel) => seen.push(channel.level));
    expect(seen).toEqual([FLOOR_DB]);
    meters.apply(levels(1, 0.5, [["a", 1]]), 0);
    expect(seen.at(-1)).toBe(0);
    expect(meters.get(MASTER_RIGHT).level).toBeCloseTo(-6.02, 2);
    expect(frames.run(1000)).toBe(1);
    expect(seen.at(-1)).toBeCloseTo(-24);
    // Long enough for everything to reach the floor: the loop ends.
    frames.run(5000);
    expect(frames.run(6000)).toBe(0);
    expect(meters.get(MASTER_LEFT).level).toBe(FLOOR_DB);
  });

  it("keeps the clip light until it is cleared", () => {
    const frames = fakeFrames();
    const meters = createMeters(frames.frame);
    meters.apply(levels(1.5, 0.2), 0);
    frames.run(5000);
    frames.run(9000);
    expect(meters.get(MASTER_LEFT).clipped).toBe(true);
    meters.clearClip([MASTER_LEFT, MASTER_RIGHT]);
    expect(meters.get(MASTER_LEFT).clipped).toBe(false);
  });

  it("feeds the limiter's reduction to its subscribers and releases it", () => {
    const frames = fakeFrames();
    const meters = createMeters(frames.frame);
    const seen: number[] = [];
    meters.subscribeReduction((meter) => seen.push(meter.db));
    meters.apply(levels(0.5, 0.5, [], 4), 0);
    expect(seen).toEqual([0, 4]);
    frames.run(500);
    expect(meters.reduction().db).toBe(4);
    frames.run(3000);
    frames.run(4000);
    expect(meters.reduction().db).toBe(0);
    meters.apply(levels(0.5, 0.5, [], 2), 5000);
    meters.reset();
    expect(seen.at(-1)).toBe(0);
  });
});
