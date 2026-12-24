/**
 * The speed-curve graph (design `compound-group-speed-curves.md` §3.7): the clip from start to end
 * against its speed on a logarithmic axis, on the shared `PointGraph`. A point's `x` is a share of
 * the clip, so a clip that gets longer or shorter during a drag never moves the points.
 */
import { useEffect, useRef } from "react";

import type { CurvePoint, Time } from "@/bindings";
import { speedFactorText } from "@/features/timeline/retime";
import { t } from "@/i18n";
import type { GestureSender } from "@/ipc/gesture";
import { displayTime, playheadStore } from "@/stores/playheadStore";

import { PointGraph, VIEW } from "./PointGraph";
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
  const tc = t.inspector.speed.curve;

  const drag = (index: number, dx: number, dy: number) => {
    const point = points[index];
    if (!point) return [...points];
    // A sideways drag keeps the exact speed.
    const speed = dy === 0 ? point.speed : draggedSpeed(speedToLevel(point.speed) + dy);
    return movePoint(points, index, point.x + dx * CURVE_FULL, speed);
  };

  /** Without a place (the button): on the curve at the playhead, else in the widest gap. */
  const add = (at: { x: number; y: number } | null) => {
    const inserted = () => {
      if (at) return insertPoint(points, at.x * CURVE_FULL, draggedSpeed(at.y));
      const playhead = clipFraction(clip, playheadStore.getState().time);
      return (
        (playhead === null ? null : insertPoint(points, playhead * CURVE_FULL)) ??
        insertPoint(points, widestGap(points))
      );
    };
    const added = inserted();
    return added && { value: added.points, index: added.index };
  };

  return (
    <div className="flex flex-wrap gap-1.5">
      <div
        aria-hidden
        className="flex w-6 shrink-0 flex-col justify-between py-2 text-right text-2xs leading-none text-muted-foreground tabular-nums"
      >
        {GRID.map((speed) => (
          <span key={speed}>{t.inspector.speed.preset(speedFactorText(speed))}</span>
        ))}
      </div>
      <PointGraph
        points={points.map((point, index) => ({
          x: point.x / CURVE_FULL,
          y: speedToLevel(point.speed),
          label: tc.point(index + 1, points.length),
          min: CURVE_MIN_SPEED,
          max: CURVE_MAX_SPEED,
          value: point.speed,
          valueText: tc.pointValue(
            speedFactorText(point.speed),
            Math.round((point.x / CURVE_FULL) * 100),
          ),
          readout: t.inspector.speed.preset(speedFactorText(point.speed)),
          vertical: isEndPoint(points, index),
        }))}
        label={tc.graph}
        testId="speed-curve"
        className="h-28"
        disabled={disabled}
        send={send}
        drag={drag}
        nudge={(index, key, fine) => nudgePoint(points, index, key, fine)}
        remove={(index) => removePoint(points, index)}
        add={add}
        full={points.length >= CURVE_MAX_POINTS}
        hint={tc.hint}
        addLabel={tc.addPoint}
        overlay={<PlayheadLine clip={clip} />}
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
      </PointGraph>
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
