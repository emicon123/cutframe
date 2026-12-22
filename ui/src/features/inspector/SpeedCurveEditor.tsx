/**
 * The speed-curve graph (design `compound-group-speed-curves.md` §3.7): the clip from start to end
 * against its speed on a logarithmic axis. Dragging a point is one gesture that sends the whole
 * curve; what is drawn is Rust's answer. A point's `x` is a share of the clip, and a drag is
 * measured from the graph and the curve as they were at the press, so a clip that gets longer or
 * shorter meanwhile never moves the points under the pointer.
 *
 * The points are HTML sliders over an SVG, so each one takes focus and keys: arrows (Shift: fine),
 * Home / End, Delete.
 */
import { Plus } from "lucide-react";
import { type KeyboardEvent, type MouseEvent, type PointerEvent, useEffect, useRef, useState } from "react";

import type { CurvePoint, Time } from "@/bindings";
import { Button } from "@/components/ui/button";
import { pastThreshold } from "@/features/timeline/hitTest";
import { speedFactorText } from "@/features/timeline/retime";
import { t } from "@/i18n";
import { beginGesture, type Gesture, type GestureSender, startPointerGesture } from "@/ipc/gesture";
import { cn } from "@/lib/utils";
import { displayTime, playheadStore } from "@/stores/playheadStore";

import {
  clipFraction,
  CURVE_FULL,
  CURVE_MAX_POINTS,
  CURVE_MAX_SPEED,
  CURVE_MIN_SPEED,
  draggedSpeed,
  insertPoint,
  isEndPoint,
  movePoint,
  nudgePoint,
  removePoint,
  speedCurvePath,
  speedToLevel,
  widestGap,
} from "./speedCurve";

/** The SVG's own units; it is stretched over the graph, the strokes are not. */
const VIEW = 100;
/** Grid lines, in percent of normal speed. */
const GRID = [1000, 100, 10] as const;

const percent = (fraction: number) => `${fraction * 100}%`;

export type SpeedCurveEditorProps = {
  points: readonly CurvePoint[];
  /** The clip whose span the graph shows, for the playhead. */
  clip: { start: Time; duration: Time };
  disabled?: boolean;
  send: GestureSender<CurvePoint[]>;
};

export function SpeedCurveEditor({ points, clip, disabled = false, send }: SpeedCurveEditorProps) {
  const graph = useRef<HTMLDivElement>(null);
  const handles = useRef<(HTMLDivElement | null)[]>([]);
  const drag = useRef<Gesture<CurvePoint[]> | null>(null);
  /** The focused point (a pressed one takes focus): it shows its speed. */
  const [active, setActive] = useState<number | null>(null);
  // A drag still open when the editor goes away (selection or tab changed) is cancelled.
  useEffect(() => () => void drag.current?.cancel(), []);

  const commit = (next: CurvePoint[]) => void beginGesture(send).commit(next);
  const add = (added: ReturnType<typeof insertPoint>) => {
    if (!added) return;
    commit(added.points);
    // The handle at this index becomes the new point's once Rust answers.
    handles.current[added.index]?.focus();
  };
  const remove = (index: number) => {
    const next = removePoint(points, index);
    if (next) commit(next);
  };

  const onPointerDown = (index: number) => (event: PointerEvent<HTMLDivElement>) => {
    const point = points[index];
    const rect = graph.current?.getBoundingClientRect();
    if (disabled || event.button !== 0 || !point || !rect || rect.width === 0 || rect.height === 0) return;
    event.preventDefault();
    const handle = event.currentTarget;
    const { pointerId, clientX: x0, clientY: y0 } = event;
    handle.focus();
    handle.setPointerCapture(pointerId);

    const level = speedToLevel(point.speed);
    const valueAt = (e: globalThis.PointerEvent) => {
      const x = point.x + ((e.clientX - x0) / rect.width) * CURVE_FULL;
      // A sideways drag keeps the exact speed.
      const speed = e.clientY === y0 ? point.speed : draggedSpeed(level - (e.clientY - y0) / rect.height);
      return movePoint(points, index, x, speed);
    };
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
      // Also on an end point, which stays: the editor's Delete would remove the clip.
      event.preventDefault();
      remove(index);
      return;
    }
    const next = nudgePoint(points, index, event.key, event.shiftKey);
    if (!next) return;
    event.preventDefault();
    commit(next);
  };

  const onDoubleClick = (event: MouseEvent<HTMLDivElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    if (disabled || rect.width === 0 || rect.height === 0) return;
    const x = ((event.clientX - rect.left) / rect.width) * CURVE_FULL;
    add(insertPoint(points, x, draggedSpeed(1 - (event.clientY - rect.top) / rect.height)));
  };

  /** The keyboard's way to add: on the curve at the playhead, else in the widest gap. */
  const addAtPlayhead = () => {
    const at = clipFraction(clip, playheadStore.getState().time);
    add(
      (at === null ? null : insertPoint(points, at * CURVE_FULL)) ?? insertPoint(points, widestGap(points)),
    );
  };

  const shown = active === null ? undefined : points[active];
  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex gap-1.5">
        <div
          aria-hidden
          className="flex w-6 shrink-0 flex-col justify-between py-2 text-right text-2xs leading-none text-muted-foreground tabular-nums"
        >
          {GRID.map((speed) => (
            <span key={speed}>{t.inspector.speed.preset(speedFactorText(speed))}</span>
          ))}
        </div>
        <div className="min-w-0 flex-1 rounded-md bg-muted px-2 py-3">
          <div
            ref={graph}
            role="group"
            aria-label={t.inspector.speed.curve.graph}
            data-testid="speed-curve-editor"
            className={cn("relative h-28 touch-none select-none", disabled && "opacity-50")}
            onDoubleClick={onDoubleClick}
          >
            <svg
              aria-hidden
              viewBox={`0 0 ${VIEW} ${VIEW}`}
              preserveAspectRatio="none"
              className="absolute inset-0 size-full overflow-visible"
            >
              {GRID.map((speed) => {
                const y = (1 - speedToLevel(speed)) * VIEW;
                return (
                  <line
                    key={speed}
                    x1={0}
                    x2={VIEW}
                    y1={y}
                    y2={y}
                    vectorEffect="non-scaling-stroke"
                    strokeDasharray={speed === 100 ? "4 3" : undefined}
                    className={speed === 100 ? "stroke-muted-foreground" : "stroke-border"}
                  />
                );
              })}
              <path
                d={speedCurvePath(points, VIEW, VIEW)}
                vectorEffect="non-scaling-stroke"
                strokeWidth={2}
                className="fill-none stroke-primary"
              />
            </svg>
            <PlayheadLine clip={clip} />
            {points.map((point, index) => (
              <div
                // By index: a dragged point keeps its element, and so its pointer capture and focus.
                key={index}
                ref={(element) => {
                  handles.current[index] = element;
                }}
                role="slider"
                tabIndex={disabled ? -1 : 0}
                aria-label={t.inspector.speed.curve.point(index + 1, points.length)}
                aria-orientation="vertical"
                aria-valuemin={CURVE_MIN_SPEED}
                aria-valuemax={CURVE_MAX_SPEED}
                aria-valuenow={point.speed}
                aria-valuetext={t.inspector.speed.curve.pointValue(
                  speedFactorText(point.speed),
                  Math.round((point.x / CURVE_FULL) * 100),
                )}
                aria-disabled={disabled}
                data-testid={`speed-curve-point-${index}`}
                className={cn(
                  "absolute size-3 -translate-x-1/2 -translate-y-1/2 rounded-full border-2 border-background bg-foreground outline-none focus-visible:ring-2 focus-visible:ring-ring",
                  !disabled && (isEndPoint(points, index) ? "cursor-ns-resize" : "cursor-grab"),
                )}
                style={{ left: percent(point.x / CURVE_FULL), top: percent(1 - speedToLevel(point.speed)) }}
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
                data-testid="speed-curve-readout"
                className={cn(
                  "pointer-events-none absolute rounded-sm bg-popover px-1 py-0.5 text-2xs text-popover-foreground tabular-nums",
                  // Kept inside the graph: beside the point, on the side with more room.
                  shown.x > CURVE_FULL / 2 ? "-translate-x-[calc(100%+0.5rem)]" : "translate-x-2",
                  speedToLevel(shown.speed) > 0.5 ? "translate-y-1" : "-translate-y-[calc(100%+0.25rem)]",
                )}
                style={{ left: percent(shown.x / CURVE_FULL), top: percent(1 - speedToLevel(shown.speed)) }}
              >
                {t.inspector.speed.preset(speedFactorText(shown.speed))}
              </output>
            )}
          </div>
        </div>
      </div>
      <div className="flex items-start justify-between gap-2">
        <p className="text-xs text-muted-foreground">{t.inspector.speed.curve.hint}</p>
        <Button
          size="xs"
          variant="outline"
          data-testid="speed-curve-add"
          disabled={disabled || points.length >= CURVE_MAX_POINTS}
          onClick={addAtPlayhead}
        >
          <Plus aria-hidden />
          {t.inspector.speed.curve.addPoint}
        </Button>
      </div>
    </div>
  );
}

/** The playhead over the graph. Moved from the store directly: playback re-renders nothing. */
function PlayheadLine({ clip: { start, duration } }: { clip: { start: Time; duration: Time } }) {
  const line = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const update = () => {
      const element = line.current;
      if (!element) return;
      const time = displayTime(playheadStore.getState(), performance.now(), start + duration);
      const at = clipFraction({ start, duration }, time);
      element.hidden = at === null;
      if (at !== null) element.style.left = percent(at);
    };
    update();
    return playheadStore.subscribe(update);
  }, [start, duration]);
  return (
    <div
      ref={line}
      hidden
      aria-hidden
      data-testid="speed-curve-playhead"
      className="pointer-events-none absolute -inset-y-3 w-px bg-(--playhead)"
    />
  );
}
