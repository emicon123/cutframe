import { describe, expect, it } from "vitest";

import type { ClipValues } from "@/bindings";

import {
  createClipEvaluator,
  createPlayheadThrottle,
  PLAYING_INTERVAL_MS,
  type ThrottleTimers,
} from "./throttle";

/** Manual timers: frames run on `frame()`, timeouts on `advance(ms)`. */
function fakeTimers() {
  let now = 0;
  let id = 0;
  const frames = new Map<number, () => void>();
  const timeouts = new Map<number, { at: number; callback: () => void }>();
  const timers: ThrottleTimers = {
    now: () => now,
    frame: (callback) => (frames.set(++id, callback), id),
    cancelFrame: (handle) => void frames.delete(handle),
    timeout: (callback, ms) => (timeouts.set(++id, { at: now + ms, callback }), id),
    cancelTimeout: (handle) => void timeouts.delete(handle),
  };
  return {
    timers,
    frame() {
      const due = [...frames.values()];
      frames.clear();
      for (const callback of due) callback();
    },
    advance(ms: number) {
      now += ms;
      for (const [handle, timeout] of [...timeouts]) {
        if (timeout.at > now) continue;
        timeouts.delete(handle);
        timeout.callback();
      }
    },
    pending: () => frames.size + timeouts.size,
  };
}

describe("createPlayheadThrottle", () => {
  it("emits at most once per animation frame while paused, with the latest time", () => {
    const clock = fakeTimers();
    const emitted: number[] = [];
    const throttle = createPlayheadThrottle((time) => emitted.push(time), clock.timers);
    throttle.push(1, false);
    throttle.push(2, false);
    throttle.push(3, false);
    expect(emitted).toEqual([]);
    clock.frame();
    expect(emitted).toEqual([3]);
    throttle.push(4, false);
    clock.frame();
    expect(emitted).toEqual([3, 4]);
  });

  it("emits about every 100 ms while playing", () => {
    const clock = fakeTimers();
    const emitted: number[] = [];
    const throttle = createPlayheadThrottle((time) => emitted.push(time), clock.timers);
    throttle.push(1, true);
    clock.advance(0);
    expect(emitted).toEqual([1]);
    // Ticks at ~60 Hz for 90 ms: nothing more yet.
    for (let tick = 2; tick <= 7; tick++) {
      throttle.push(tick, true);
      clock.advance(15);
    }
    expect(emitted).toEqual([1]);
    clock.advance(PLAYING_INTERVAL_MS);
    expect(emitted).toEqual([1, 7]);
  });

  it("shows the paused frame at the next animation frame instead of waiting for the interval", () => {
    const clock = fakeTimers();
    const emitted: number[] = [];
    const throttle = createPlayheadThrottle((time) => emitted.push(time), clock.timers);
    throttle.push(1, true);
    clock.advance(0);
    throttle.push(2, true);
    throttle.push(3, false);
    clock.frame();
    expect(emitted).toEqual([1, 3]);
    expect(clock.pending()).toBe(0);
  });

  it("stops on dispose", () => {
    const clock = fakeTimers();
    const emitted: number[] = [];
    const throttle = createPlayheadThrottle((time) => emitted.push(time), clock.timers);
    throttle.push(1, false);
    throttle.dispose();
    clock.frame();
    expect(emitted).toEqual([]);
  });
});

const values = (opacity: number): ClipValues => ({
  visual: {
    position: { x: 0, y: 0 },
    scale: { x: 1, y: 1 },
    rotation: 0,
    opacity,
    crop: {
      left: 0,
      top: 0,
      right: 0,
      bottom: 0,
    },
  },
  volume: null,
  effects: [],
});

describe("createClipEvaluator", () => {
  it("keeps one batch in flight and collapses the requests meanwhile into the newest", async () => {
    const calls: [string, number][] = [];
    const resolvers: (() => void)[] = [];
    const results: [number, string[]][] = [];
    const evaluator = createClipEvaluator(
      (clip, at) => {
        calls.push([clip, at]);
        return new Promise((resolve) => resolvers.push(() => resolve(values(at / 10))));
      },
      (map, request) => results.push([request.at, [...map.keys()]]),
    );
    evaluator.request({ clips: ["a", "b"], at: 1, revision: 1 });
    evaluator.request({ clips: ["a", "b"], at: 2, revision: 1 });
    evaluator.request({ clips: ["a", "b"], at: 3, revision: 1 });
    expect(calls).toEqual([
      ["a", 1],
      ["b", 1],
    ]);
    resolvers.splice(0).forEach((resolve) => resolve());
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(results).toEqual([[1, ["a", "b"]]]);
    expect(calls.slice(2)).toEqual([
      ["a", 3],
      ["b", 3],
    ]);
  });

  it("skips a request equal to the last one and leaves out clips that fail", async () => {
    const results: string[][] = [];
    let calls = 0;
    const evaluator = createClipEvaluator(
      (clip) => (
        calls++,
        clip === "gone" ? Promise.reject(new Error("unknown clip")) : Promise.resolve(values(1))
      ),
      (map) => results.push([...map.keys()]),
    );
    evaluator.request({ clips: ["a", "gone"], at: 5, revision: 2 });
    await new Promise((resolve) => setTimeout(resolve, 0));
    evaluator.request({ clips: ["a", "gone"], at: 5, revision: 2 });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(results).toEqual([["a"]]);
    expect(calls).toBe(2);
    // A model change asks again.
    evaluator.request({ clips: ["a", "gone"], at: 5, revision: 3 });
    expect(calls).toBe(4);
  });
});
