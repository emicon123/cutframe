/**
 * The custom easing graph (F2.60): the curve from one keyframe to the next as time (x) against
 * progress (y), with two draggable control points. `x` stays in `0..=1` (time never runs
 * backwards), `y` may overshoot within the graph. A drag previews the curve here and sends one
 * `setKeyframeEasing` on release (the command has no gesture phases); arrow keys move a focused
 * point one step and send it at once. Escape during a drag puts the curve back.
 */
import { type KeyboardEvent, type PointerEvent, useRef, useState } from "react";

import type { Easing } from "@/bindings";
import { t } from "@/i18n";
import { cn } from "@/lib/utils";

import {
  type Bezier,
  bezierOf,
  clampBezier,
  curvePath,
  easingFromBezier,
  fromGraph,
  type GraphBox,
  PRESET_BEZIER,
  toGraph,
} from "./easing";

const BOX: GraphBox = { size: 120, pad: 10 };
const VIEW = BOX.size + 2 * BOX.pad;
/** One arrow-key step of a control point; Shift moves ten times as far. */
export const BEZIER_KEY_STEP = 0.01;

type Handle = 1 | 2;

/** Where arrow key `key` moves control point `handle` (clamped); `null` for other keys. */
export function nudgeBezier(points: Bezier, handle: Handle, key: string, large: boolean): Bezier | null {
  const step = BEZIER_KEY_STEP * (large ? 10 : 1);
  const dx = key === "ArrowLeft" ? -step : key === "ArrowRight" ? step : 0;
  const dy = key === "ArrowDown" ? -step : key === "ArrowUp" ? step : 0;
  if (dx === 0 && dy === 0) return null;
  return clampBezier(
    handle === 1
      ? { ...points, x1: points.x1 + dx, y1: points.y1 + dy }
      : { ...points, x2: points.x2 + dx, y2: points.y2 + dy },
  );
}

export type BezierEditorProps = {
  /** The keyframes' easing; `null` when they differ (the graph shows a straight line). */
  easing: Easing | null;
  disabled?: boolean;
  onChange: (easing: Easing) => void;
};

export function BezierEditor({ easing, disabled = false, onChange }: BezierEditorProps) {
  const svgRef = useRef<SVGSVGElement>(null);
  const [drag, setDrag] = useState<{ handle: Handle; points: Bezier } | null>(null);
  const shown: Easing = drag ? { bezier: drag.points } : (easing ?? "linear");
  // Hold is a step; its handles start where a straight line has them.
  const points = drag?.points ?? bezierOf(shown) ?? PRESET_BEZIER.linear;

  const pointAt = (event: PointerEvent) => {
    const rect = svgRef.current?.getBoundingClientRect();
    if (!rect || rect.width === 0) return null;
    const scale = VIEW / rect.width;
    return fromGraph((event.clientX - rect.left) * scale, (event.clientY - rect.top) * scale, BOX);
  };
  const moved = (handle: Handle, base: Bezier, event: PointerEvent): Bezier => {
    const at = pointAt(event);
    if (!at) return base;
    return clampBezier(handle === 1 ? { ...base, x1: at.x, y1: at.y } : { ...base, x2: at.x, y2: at.y });
  };

  const onPointerDown = (handle: Handle) => (event: PointerEvent<SVGCircleElement>) => {
    if (disabled || event.button !== 0) return;
    event.preventDefault();
    // Focused, so Escape reaches it and puts the curve back.
    event.currentTarget.focus();
    event.currentTarget.setPointerCapture(event.pointerId);
    setDrag({ handle, points: moved(handle, points, event) });
  };
  const onPointerMove = (event: PointerEvent<SVGCircleElement>) => {
    if (drag && event.currentTarget.hasPointerCapture(event.pointerId))
      setDrag({ ...drag, points: moved(drag.handle, drag.points, event) });
  };
  const onPointerUp = (event: PointerEvent<SVGCircleElement>) => {
    if (!drag) return;
    const final = moved(drag.handle, drag.points, event);
    setDrag(null);
    onChange(easingFromBezier(final));
  };
  const onKeyDown = (handle: Handle) => (event: KeyboardEvent<SVGCircleElement>) => {
    if (event.key === "Escape" && drag) {
      event.stopPropagation();
      setDrag(null);
      return;
    }
    if (disabled) return;
    const next = nudgeBezier(points, handle, event.key, event.shiftKey);
    if (!next) return;
    event.preventDefault();
    onChange(easingFromBezier(next));
  };

  const origin = toGraph(0, 0, BOX);
  const end = toGraph(1, 1, BOX);
  const handles: [Handle, number, number][] = [
    [1, points.x1, points.y1],
    [2, points.x2, points.y2],
  ];
  return (
    <svg
      ref={svgRef}
      role="group"
      aria-label={t.keyframes.easing.graph}
      viewBox={`0 0 ${VIEW} ${VIEW}`}
      className={cn("w-full max-w-48 touch-none self-center select-none", disabled && "opacity-50")}
    >
      <rect
        x={BOX.pad}
        y={toGraph(0, 1, BOX).gy}
        width={BOX.size}
        height={origin.gy - toGraph(0, 1, BOX).gy}
        className="fill-muted stroke-border"
      />
      <path d={curvePath(shown, BOX)} className="fill-none stroke-primary" strokeWidth={2} />
      {handles.map(([handle, x, y]) => {
        const anchor = handle === 1 ? origin : end;
        const at = toGraph(x, y, BOX);
        return (
          <g key={handle}>
            <line
              x1={anchor.gx}
              y1={anchor.gy}
              x2={at.gx}
              y2={at.gy}
              className="stroke-muted-foreground"
              strokeWidth={1}
            />
            <circle
              cx={at.gx}
              cy={at.gy}
              r={5}
              role="button"
              tabIndex={disabled ? -1 : 0}
              aria-label={t.keyframes.easing.handle(handle, x.toFixed(2), y.toFixed(2))}
              aria-disabled={disabled}
              className="cursor-grab fill-foreground stroke-background outline-none focus-visible:stroke-ring"
              strokeWidth={2}
              onPointerDown={onPointerDown(handle)}
              onPointerMove={onPointerMove}
              onPointerUp={onPointerUp}
              onLostPointerCapture={() => setDrag(null)}
              onKeyDown={onKeyDown(handle)}
            />
          </g>
        );
      })}
    </svg>
  );
}
