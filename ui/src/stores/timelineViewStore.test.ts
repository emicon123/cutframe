import { beforeEach, describe, expect, it } from "vitest";

import { clearRange, EMPTY_RANGE, setRangeEnd, timelineViewStore } from "./timelineViewStore";

const range = () => timelineViewStore.getState().range;

beforeEach(() => clearRange());

describe("the in/out range (F2.97)", () => {
  it("starts empty and sets each end independently", () => {
    expect(range()).toEqual(EMPTY_RANGE);
    setRangeEnd("in", 10);
    expect(range()).toEqual({ in: 10, out: null });
    setRangeEnd("out", 40);
    expect(range()).toEqual({ in: 10, out: 40 });
    setRangeEnd("in", 20);
    expect(range()).toEqual({ in: 20, out: 40 });
  });

  it("drops the other end when the new one reaches it, so the range stays valid", () => {
    setRangeEnd("in", 10);
    setRangeEnd("out", 10);
    expect(range()).toEqual({ in: null, out: 10 });
    setRangeEnd("in", 5);
    expect(range()).toEqual({ in: 5, out: 10 });
    setRangeEnd("in", 50);
    expect(range()).toEqual({ in: 50, out: null });
    setRangeEnd("out", 40);
    expect(range()).toEqual({ in: null, out: 40 });
    setRangeEnd("in", 30);
    expect(range()).toEqual({ in: 30, out: 40 });
  });

  it("clears both ends", () => {
    setRangeEnd("in", 10);
    setRangeEnd("out", 40);
    clearRange();
    expect(range()).toEqual(EMPTY_RANGE);
  });
});
