import { describe, expect, it } from "vitest";

import {
  alphaOf,
  formatScaled,
  gradientValue,
  isBold,
  parseScaled,
  primaryOf,
  subStyleValue,
  TEXT_RANGES,
  withAlpha,
} from "./textStyle";
import { TEXT_STYLE } from "./testStyle";

describe("colour opacity", () => {
  it("reads and writes the alpha of #rrggbbaa", () => {
    expect(alphaOf("#000000ff")).toBe(1);
    expect(alphaOf("#00000000")).toBe(0);
    expect(alphaOf("#00000080")).toBeCloseTo(0.5, 2);
    expect(withAlpha("#12AB34ff", 0.5)).toBe("#12ab3480");
    expect(withAlpha("#12ab34ff", 2)).toBe("#12ab34ff");
    expect(withAlpha("#12ab34ff", -1)).toBe("#12ab3400");
  });
});

describe("scaled values", () => {
  const pixels = { scale: 1080, digits: 0, range: TEXT_RANGES.size };
  const percent = { scale: 100, digits: 0, range: TEXT_RANGES.strokeWidth };

  it("shows a fraction of the canvas height as pixels and em as percent", () => {
    expect(formatScaled(0.08, pixels)).toBe("86");
    expect(formatScaled(0.08, percent)).toBe("8");
  });

  it("parses typed text back, clamped to the range", () => {
    expect(parseScaled("108 px", pixels)).toBeCloseTo(0.1);
    expect(parseScaled("5000", pixels)).toBe(1);
    expect(parseScaled("0", pixels)).toBe(0.01);
    expect(parseScaled("50%", percent)).toBe(0.3);
    expect(parseScaled("abc", percent)).toBeNull();
  });
});

describe("sub-style values (design text.md §3.1)", () => {
  it("sends the primary's whole sub-style with the edited field changed", () => {
    const primary = { ...TEXT_STYLE, stroke: { enabled: false, color: "#ff0000ff", width: 0.2 } };
    expect(subStyleValue(primary, "stroke", "enabled", true)).toEqual({
      key: "stroke",
      value: { enabled: true, color: "#ff0000ff", width: 0.2 },
    });
    expect(subStyleValue(primary, "fill", "color", "#00ff00ff")).toEqual({
      key: "fill",
      value: { color: "#00ff00ff", gradient: TEXT_STYLE.fill.gradient },
    });
  });

  it("edits the gradient inside the fill", () => {
    expect(gradientValue(TEXT_STYLE, "enabled", true)).toEqual({
      key: "fill",
      value: { color: TEXT_STYLE.fill.color, gradient: { ...TEXT_STYLE.fill.gradient, enabled: true } },
    });
  });

  it("takes the first selected title as the primary one", () => {
    const targets = [{ clip: { id: "a" } }, { clip: { id: "b" } }];
    expect(primaryOf(targets, ["x", "b", "a"])?.clip.id).toBe("b");
    expect(primaryOf(targets, [])?.clip.id).toBe("a");
    expect(primaryOf<{ clip: { id: string } }>([], ["a"])).toBeUndefined();
  });

  it("counts semibold and heavier as bold", () => {
    expect(isBold(TEXT_STYLE)).toBe(false);
    expect(isBold({ ...TEXT_STYLE, font: { ...TEXT_STYLE.font, weight: 600 } })).toBe(true);
  });
});
