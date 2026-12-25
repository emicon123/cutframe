/**
 * A graph with draggable points: the shared part of the speed-curve and colour-curve editors.
 * Dragging a point is one gesture that sends the whole curve; what is drawn is Rust's answer. A
 * drag is measured from the graph and the curve as they were at the press, so an answer that moves
 * the points meanwhile never moves the one under the pointer.
 *
 * The points are HTML sliders over an SVG, so each one takes focus and keys: arrows (Shift: fine),
 * Home / End, Delete.
 */
import { Plus } from "lucide-react";
import {
  type KeyboardEvent,
  type MouseEvent,
  type PointerEvent,
  type ReactNode,
  useEffect,
  useRef,
  useState,
} from "react";

import { Button } from "@/components/ui/button";
import { pastThreshold } from "@/features/timeline/hitTest";
import { beginGesture, type Gesture, type GestureSender, startPointerGesture } from "@/ipc/gesture";
import { cn } from "@/lib/utils";

/** The SVG's own units; it is stretched over the graph, the strokes are not. */
export const VIEW = 100;

const percent = (fraction: number) => `${fraction * 100}%`;

/** One point as shown: its place (fractions of the graph, `y` up) and its slider. */
export type GraphPoint = {
  x: number;
  y: number;
  label: string;
  min: number;
  max: number;
  value: number;
  valueText: string;
  /** Shown beside the point while it has focus. */
  readout: string;
  /** The point only moves up and down. */
  vertical: boolean;
};

export type PointGraphProps<V> = {
  points: readonly GraphPoint[];
  label: string;
  /** Prefix of the test ids: `<testId>-editor`, `-point-<n>`, `-readout`, `-add`. */
  testId: string;
  className: string;
  disabled: boolean;
  send: GestureSender<V>;
  /** The curve with point `index` moved by a share of the graph (`dy` up). */
  drag: (index: number, dx: number, dy: number) => V;
  /** The curve after a key on point `index`; `null` for keys it does not use. */
  nudge: (index: number, key: string, fine: boolean) => V | null;
  /** The curve without point `index`; `null` when the point has to stay. */
  remove: (index: number) => V | null;
  /** The curve with a new point: where a double-click was, or anywhere useful for the button. */
  add: (at: { x: number; y: number } | null) => { value: V; index: number } | null;
  full: boolean;
  hint: string;
  addLabel: string;
  /** The grid and the line, in `VIEW` × `VIEW` units. */
  children: ReactNode;
  /** Drawn between the SVG and the points. */
  overlay?: ReactNode;
};

export function PointGraph<V>({
  points,
  label,
  testId,
  className,
  disabled,
  send,
  drag: dragged,
  nudge,
  remove: removed,
  add: added,
  full,
  hint,
  addLabel,
  children,
  overlay,
}: PointGraphProps<V>) {
  const graph = useRef<HTMLDivElement>(null);
  const handles = useRef<(HTMLDivElement | null)[]>([]);
  const drag = useRef<Gesture<V> | null>(null);
  /** The focused point (a pressed one takes focus): it shows its readout. */
  const [active, setActive] = useState<number | null>(null);
  // A drag still open when the editor goes away (selection or tab changed) is cancelled.
  useEffect(() => () => void drag.current?.cancel(), []);

  const commit = (next: V) => void beginGesture(send).commit(next);
  const add = (at: { x: number; y: number } | null) => {
    const next = added(at);
    if (!next) return;
    commit(next.value);
    // The handle at this index becomes the new point's once Rust answers.
    handles.current[next.index]?.focus();
  };
  const remove = (index: number) => {
    const next = removed(index);
    if (next !== null) commit(next);
  };

  const onPointerDown = (index: number) => (event: PointerEvent<HTMLDivElement>) => {
    const rect = graph.current?.getBoundingClientRect();
    if (disabled || event.button !== 0 || !rect || rect.width === 0 || rect.height === 0) return;
    event.preventDefault();
    const handle = event.currentTarget;
    const { pointerId, clientX: x0, clientY: y0 } = event;
    handle.focus();
    handle.setPointerCapture(pointerId);

    const valueAt = (e: globalThis.PointerEvent) =>
      dragged(index, (e.clientX - x0) / rect.width, (y0 - e.clientY) / rect.height);
    // A press that does not move sends nothing, so a double-click only removes the point.
    const onMove = (e: globalThis.PointerEvent) => {
      if (e.pointerId !== pointerId || !pastThreshold(e.clientX - x0, e.clientY - y0)) return;
      detach();
      drag.current = startPointerGesture(handle, pointerId, { send, valueAt });
      drag.current.update(valueAt(e));
    };
    const detach = () => {
      handle.removeEventListener("pointermove", onMove);
      handle.removeEventListener("pointerup", detach);
      handle.removeEventListener("lostpointercapture", detach);
    };
    handle.addEventListener("pointermove", onMove);
    handle.addEventListener("pointerup", detach);
    handle.addEventListener("lostpointercapture", detach);
  };

  const onKeyDown = (index: number) => (event: KeyboardEvent<HTMLDivElement>) => {
    if (disabled || event.ctrlKey || event.metaKey || event.altKey) return;
    if (event.key === "Delete" || event.key === "Backspace") {
      // Also on a point that stays: the editor's Delete would remove the clip.
      event.preventDefault();
      remove(index);
      return;
    }
    const next = nudge(index, event.key, event.shiftKey);
    if (next === null) return;
    event.preventDefault();
    commit(next);
  };

  const onDoubleClick = (event: MouseEvent<HTMLDivElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    if (disabled || rect.width === 0 || rect.height === 0) return;
    add({
      x: (event.clientX - rect.left) / rect.width,
      y: 1 - (event.clientY - rect.top) / rect.height,
    });
  };

  const shown = active === null ? undefined : points[active];
  return (
    <>
      <div className="min-w-0 flex-1 rounded-md bg-muted px-2 py-3">
        <div
          ref={graph}
          role="group"
          aria-label={label}
          data-testid={`${testId}-editor`}
          className={cn("relative touch-none select-none", className, disabled && "opacity-50")}
          onDoubleClick={onDoubleClick}
        >
          <svg
            aria-hidden
            viewBox={`0 0 ${VIEW} ${VIEW}`}
            preserveAspectRatio="none"
            className="absolute inset-0 size-full overflow-visible"
          >
            {children}
          </svg>
          {overlay}
          {points.map((point, index) => (
            <div
              // By index: a dragged point keeps its element, and so its pointer capture and focus.
              key={index}
              ref={(element) => {
                handles.current[index] = element;
              }}
              role="slider"
              tabIndex={disabled ? -1 : 0}
              aria-label={point.label}
              aria-orientation="vertical"
              aria-valuemin={point.min}
              aria-valuemax={point.max}
              aria-valuenow={point.value}
              aria-valuetext={point.valueText}
              aria-disabled={disabled}
              data-testid={`${testId}-point-${index}`}
              className={cn(
                "absolute size-3 -translate-x-1/2 -translate-y-1/2 rounded-full border-2 border-background bg-foreground outline-none focus-visible:ring-2 focus-visible:ring-ring",
                !disabled && (point.vertical ? "cursor-ns-resize" : "cursor-grab"),
              )}
              style={{ left: percent(point.x), top: percent(1 - point.y) }}
              onPointerDown={onPointerDown(index)}
              onKeyDown={onKeyDown(index)}
              onFocus={() => setActive(index)}
              onBlur={() => setActive(null)}
              onDoubleClick={(event) => {
                event.stopPropagation();
                if (!disabled) remove(index);
              }}
            />
          ))}
          {shown && (
            <output
              data-testid={`${testId}-readout`}
              className={cn(
                "pointer-events-none absolute rounded-sm bg-popover px-1 py-0.5 text-2xs whitespace-nowrap text-popover-foreground tabular-nums",
                // Kept inside the graph: beside the point, on the side with more room.
                shown.x > 0.5 ? "-translate-x-[calc(100%+0.5rem)]" : "translate-x-2",
                shown.y > 0.5 ? "translate-y-1" : "-translate-y-[calc(100%+0.25rem)]",
              )}
              style={{ left: percent(shown.x), top: percent(1 - shown.y) }}
            >
              {shown.readout}
            </output>
          )}
        </div>
      </div>
      <div className="flex basis-full items-start justify-between gap-2">
        <p className="text-xs text-muted-foreground">{hint}</p>
        <Button
          size="xs"
          variant="outline"
          data-testid={`${testId}-add`}
          disabled={disabled || full}
          onClick={() => add(null)}
        >
          <Plus aria-hidden />
          {addLabel}
        </Button>
      </div>
    </>
  );
}
