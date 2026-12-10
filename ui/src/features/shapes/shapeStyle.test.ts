import { describe, expect, it } from "vitest";

import { defaultShapeStyle, hasCornerRadius, SHAPE_DEFAULT_SIZES, SHAPE_KINDS } from "./shapeStyle";

describe("shape defaults (design `stickers-shapes.md` §3.3)", () => {
  it("starts every kind at Rust's default box, white fill and no stroke", () => {
    for (const kind of SHAPE_KINDS) {
      expect(defaultShapeStyle(kind)).toEqual({
        kind,
        size: SHAPE_DEFAULT_SIZES[kind],
        cornerRadius: 0,
        fill: "#ffffffff",
        stroke: null,
      });
    }
  });

  it("mirrors Rust's default sizes", () => {
    expect(SHAPE_DEFAULT_SIZES).toEqual({
      rectangle: { x: 0.4, y: 0.25 },
      ellipse: { x: 0.3, y: 0.3 },
      arrow: { x: 0.4, y: 0.18 },
      line: { x: 0.4, y: 0.004 },
    });
  });

  it("gives only rectangles a corner radius field", () => {
    expect(SHAPE_KINDS.filter(hasCornerRadius)).toEqual(["rectangle"]);
  });
});
