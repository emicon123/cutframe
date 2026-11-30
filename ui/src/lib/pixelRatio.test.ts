import { afterEach, describe, expect, it, vi } from "vitest";

import { watchDevicePixelRatio } from "./pixelRatio";

type Listener = () => void;

/** A `matchMedia` stub that records the queries and their change listeners. */
function stubMatchMedia() {
  const queries: { media: string; listeners: Set<Listener> }[] = [];
  vi.stubGlobal(
    "matchMedia",
    vi.fn((media: string) => {
      const listeners = new Set<Listener>();
      queries.push({ media, listeners });
      return {
        media,
        addEventListener: (_type: string, listener: Listener) => listeners.add(listener),
        removeEventListener: (_type: string, listener: Listener) => listeners.delete(listener),
      };
    }),
  );
  return queries;
}

describe("watchDevicePixelRatio", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("reports a ratio change and watches the new ratio", () => {
    vi.stubGlobal("devicePixelRatio", 2);
    const queries = stubMatchMedia();
    const onChange = vi.fn();
    const stop = watchDevicePixelRatio(onChange);
    expect(queries.map((q) => q.media)).toEqual(["(resolution: 2dppx)"]);

    vi.stubGlobal("devicePixelRatio", 1);
    for (const listener of [...(queries[0]?.listeners ?? [])]) listener();
    expect(onChange).toHaveBeenCalledTimes(1);
    expect(queries.map((q) => q.media)).toEqual(["(resolution: 2dppx)", "(resolution: 1dppx)"]);

    stop();
    expect(queries[1]?.listeners.size).toBe(0);
  });

  it("does nothing without matchMedia", () => {
    vi.stubGlobal("matchMedia", undefined);
    const stop = watchDevicePixelRatio(vi.fn());
    expect(() => stop()).not.toThrow();
  });
});
