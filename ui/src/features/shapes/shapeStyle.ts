/**
 * What the Shape inspector section and the shape menu show and send (design
 * `stickers-shapes.md` §2, §3.3, §6; F2.75). Pure; Rust owns the style and validates every value
 * (`app-core/src/shape.rs`). The defaults and limits here mirror its constants, so a new shape
 * starts exactly where `ShapeStyle::new` puts it.
 */
import type { Rgba8, ShapeKind, ShapeStroke, ShapeStyle } from "@/bindings";

/** The kinds a shape can be, in menu order. */
export const SHAPE_KINDS: readonly ShapeKind[] = ["rectangle", "ellipse", "arrow", "line"];

/** Default box sizes in canvas widths (Rust's `ShapeKind::default_size`). */
export const SHAPE_DEFAULT_SIZES = {
  rectangle: { x: 0.4, y: 0.25 },
  ellipse: { x: 0.3, y: 0.3 },
  arrow: { x: 0.4, y: 0.18 },
  line: { x: 0.4, y: 0.004 },
} as const satisfies Record<ShapeKind, { x: number; y: number }>;

/** The model ranges (Rust's `*_RANGE` constants); fields bound sliders and typed values. */
export const SHAPE_RANGES = {
  size: [0.001, 4],
  radius: [0, 0.5],
  strokeWidth: [0.0005, 0.25],
} as const satisfies Record<string, readonly [number, number]>;

/** The fill a shape switched back on gets while it has none (`ShapeStyle::new`'s white). */
export const DEFAULT_SHAPE_FILL: Rgba8 = "#ffffffff";

/** The stroke a shape switched on gets while it has none: black, 0.2 % of the canvas width. */
export const DEFAULT_SHAPE_STROKE: ShapeStroke = { color: "#000000ff", width: 0.002 };

/** A new shape of `kind`: Rust's `ShapeStyle::new` — white fill, no stroke, square corners. */
export function defaultShapeStyle(kind: ShapeKind): ShapeStyle {
  return {
    kind,
    size: SHAPE_DEFAULT_SIZES[kind],
    cornerRadius: 0,
    fill: DEFAULT_SHAPE_FILL,
    stroke: null,
  };
}

/** Only rectangles have a corner radius; the other kinds ignore it. */
export const hasCornerRadius = (kind: ShapeKind): boolean => kind === "rectangle";
