/**
 * Inspector → Shape (F2.75; design `stickers-shapes.md` §2, §6): the kind as a read-only label
 * (fixed at creation), the box size as percent of the canvas width, the corner radius of
 * rectangles and the fill and stroke paints.
 *
 * Every value comes from the model (`ClipSource.shape.style`); one `setShapeStyle` call edits
 * every selected shape, so a slider drag is one gesture (ADR-0006) and a toggle or typed value one
 * commit. The box size is sent as a whole (`ShapeStyleValue::Size`), so on a mixed selection
 * editing one axis copies the primary shape's other axis, like a text sub-style. The last paint
 * cannot be switched off, so a shape is never invisible.
 */
import { useStore } from "zustand";

import {
  commands,
  type EditPhase,
  type Rgba8,
  type ShapeStyle,
  type ShapeStyleValue,
  type ShapeStroke,
} from "@/bindings";
import {
  DEFAULT_SHAPE_FILL,
  DEFAULT_SHAPE_STROKE,
  hasCornerRadius,
  SHAPE_RANGES,
} from "@/features/shapes/shapeStyle";
import { beginGesture, type GestureSender } from "@/ipc/gesture";
import { t } from "@/i18n";
import { selectionStore } from "@/stores/selectionStore";

import { ColorOpacity, ScaledSlider, SwitchField } from "./fields";
import { anyLocked, primaryOf, type SectionProps, shared, type Shared, shapeStyleOf } from "./sections";
import { type Scaled } from "./transformValues";

const ts = t.inspector.shape;

/** Canvas widths as percent; the sliders stop at the canvas (typed values go up to 400 %). */
const SIZE: Scaled = { scale: 100, digits: 1, range: SHAPE_RANGES.size };
const SIZE_SLIDER_MAX = 1;
/** The corner radius as percent of the shorter box side (0..50 %). */
const RADIUS: Scaled = { scale: 100, digits: 0, range: SHAPE_RANGES.radius };
/** The stroke as percent of the canvas width (0.05 % ..= 25 %). */
const STROKE_WIDTH: Scaled = { scale: 100, digits: 2, range: SHAPE_RANGES.strokeWidth };
const STROKE_SLIDER_MAX = 0.05;

const strokeOf = (style: ShapeStyle | null): ShapeStroke => style?.stroke ?? DEFAULT_SHAPE_STROKE;
const fillOf = (style: ShapeStyle | null): Rgba8 => style?.fill ?? DEFAULT_SHAPE_FILL;
/** The model keeps a number; the fallback only reaches a hand-edited or missing value. */
const strokeWidthOf = (style: ShapeStyle | null): number =>
  strokeOf(style).width ?? DEFAULT_SHAPE_STROKE.width ?? 0;

export function ShapeSection({ targets }: SectionProps) {
  const selection = useStore(selectionStore, (s) => s.clips);
  const shapes = targets.filter((item) => shapeStyleOf(item) !== null);
  const ids = shapes.map((item) => item.clip.id);
  const primaryItem = primaryOf(shapes, selection);
  const primary = primaryItem ? shapeStyleOf(primaryItem) : null;
  if (!primary || ids.length === 0) return null;

  const disabled = anyLocked(shapes);
  const send: GestureSender<ShapeStyleValue> = (value, phase: EditPhase) =>
    commands.setShapeStyle(ids, value, phase);
  /** A value shared by the shapes; `fallback` only reaches an empty selection. */
  const value = <T,>(get: (style: ShapeStyle) => T, fallback: T): Shared<T> =>
    shared(
      shapes,
      (item) => {
        const style = shapeStyleOf(item);
        return style ? get(style) : fallback;
      },
      fallback,
    );
  const commit = (next: ShapeStyleValue) => void beginGesture(send).commit(next);

  const kind = value((s) => s.kind, primary.kind);
  const width = value((s) => s.size.x ?? 0, primary.size.x ?? 0);
  const height = value((s) => s.size.y ?? 0, primary.size.y ?? 0);
  const radius = value((s) => s.cornerRadius ?? 0, primary.cornerRadius ?? 0);
  const fillOn = value((s) => s.fill != null, primary.fill != null);
  const fill = value(fillOf, fillOf(primary));
  const strokeOn = value((s) => s.stroke != null, primary.stroke != null);
  const strokeColor = shared(shapes, (item) => strokeOf(shapeStyleOf(item)).color, strokeOf(primary).color);
  const strokeWidth = shared(shapes, (item) => strokeWidthOf(shapeStyleOf(item)), strokeWidthOf(primary));
  const stroke: ShapeStroke = { color: strokeOf(primary).color, width: strokeWidthOf(primary) };
  // A paint that is the shape's only one cannot be switched off (Rust rejects that style).
  const fillIsLast = shapes.every((item) => shapeStyleOf(item)?.stroke == null);
  const strokeIsLast = shapes.every((item) => shapeStyleOf(item)?.fill == null);

  return (
    <>
      <div className="flex items-center justify-between gap-2 text-xs">
        <span className="text-muted-foreground">{ts.kind}</span>
        <span data-testid="inspector-shape-kind">
          {kind.mixed ? t.inspector.mixed : ts.kinds[kind.value]}
        </span>
      </div>
      <ScaledSlider
        label={ts.width}
        value={width}
        disabled={disabled}
        scaled={SIZE}
        sliderMax={SIZE_SLIDER_MAX}
        unit={t.inspector.units.percent}
        send={(next, phase) => send({ key: "size", value: { x: next, y: height.value } }, phase)}
        testId="inspector-shape-width"
      />
      <ScaledSlider
        label={ts.height}
        value={height}
        disabled={disabled}
        scaled={SIZE}
        sliderMax={SIZE_SLIDER_MAX}
        unit={t.inspector.units.percent}
        send={(next, phase) => send({ key: "size", value: { x: width.value, y: next } }, phase)}
        testId="inspector-shape-height"
      />
      {!kind.mixed && hasCornerRadius(kind.value) && (
        <ScaledSlider
          label={ts.cornerRadius}
          value={radius}
          disabled={disabled}
          scaled={RADIUS}
          unit={t.inspector.units.percent}
          send={(next, phase) => send({ key: "cornerRadius", value: next }, phase)}
          testId="inspector-shape-radius"
        />
      )}
      <SwitchField
        label={ts.fill.enabled}
        enabled={fillOn}
        disabled={disabled || fillIsLast}
        onChange={(on) => commit({ key: "fill", value: on ? fill.value : null })}
        testId="inspector-shape-fill-switch"
      >
        <ColorOpacity
          labels={ts.fill}
          color={fill}
          disabled={disabled}
          send={(color, phase) => send({ key: "fill", value: color }, phase)}
          testId="inspector-shape-fill"
        />
      </SwitchField>
      <SwitchField
        label={ts.stroke.enabled}
        enabled={strokeOn}
        disabled={disabled || strokeIsLast}
        onChange={(on) => commit({ key: "stroke", value: on ? stroke : null })}
        testId="inspector-shape-stroke-switch"
      >
        <ColorOpacity
          labels={ts.stroke}
          color={strokeColor}
          disabled={disabled}
          send={(color, phase) => send({ key: "stroke", value: { ...stroke, color } }, phase)}
          testId="inspector-shape-stroke"
        />
        <ScaledSlider
          label={ts.stroke.width}
          value={strokeWidth}
          disabled={disabled}
          scaled={STROKE_WIDTH}
          sliderMax={STROKE_SLIDER_MAX}
          unit={t.inspector.units.percent}
          send={(next, phase) => send({ key: "stroke", value: { ...stroke, width: next } }, phase)}
          testId="inspector-shape-stroke-width"
        />
      </SwitchField>
    </>
  );
}
