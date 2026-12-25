/**
 * Inspector → Adjust → Curves (F3.26, design `curves-hsl.md` §6): one graph and a button per curve
 * of the `adjust` package. A drag is one gesture; double-click adds or removes a point.
 */
import { RotateCcw } from "lucide-react";
import { useState } from "react";

import type { CurveDomain, ParamInfo_Serialize } from "@/bindings";
import { Button } from "@/components/ui/button";
import { localized } from "@/features/library/effects";
import { ensureAdjust, lookParamSender } from "@/features/looks/lookActions";
import {
  type ControlPoint,
  CURVE_MAX_POINTS,
  curvePath,
  dragPoint,
  insertPoint,
  movePoint,
  nudgePoint,
  removePoint,
  shownPoints,
  storedPoints,
  widestGap,
} from "@/features/looks/curve";
import { type KindMap, lookOf } from "@/features/looks/looks";
import { locale, t } from "@/i18n";
import { beginGesture } from "@/ipc/gesture";
import { cn } from "@/lib/utils";

import { PointGraph, VIEW } from "./PointGraph";
import type { InspectorItem } from "./sections";

const tc = t.inspector.adjust.curves;

/** Line colours of the channel curves; the others use the accent colour. */
const STROKES: Partial<Record<string, string>> = {
  curveMaster: "stroke-foreground",
  curveRed: "stroke-red-500",
  curveGreen: "stroke-green-500",
  curveBlue: "stroke-blue-500",
};

/** What the horizontal axis of a curve stands for, as a strip under the graph. */
const AXES: Readonly<Record<CurveDomain, string>> = {
  tone: "bg-linear-to-r from-black to-white",
  luma: "bg-linear-to-r from-black to-white",
  hue: "bg-[linear-gradient(to_right,#f00,#ff0,#0f0,#0ff,#00f,#f0f,#f00)]",
};

const isShort = (id: string): id is keyof typeof tc.short => id in tc.short;

export function CurvesGroup({
  params,
  targets,
  kinds,
  disabled,
}: {
  params: readonly ParamInfo_Serialize[];
  targets: readonly InspectorItem[];
  kinds: KindMap;
  disabled: boolean;
}) {
  const [chosen, setChosen] = useState<string | null>(null);
  const param = params.find((p) => p.id === chosen) ?? params[0];
  if (param?.spec.type !== "curve") return null;
  const { domain } = param.spec;

  const stored = (item: InspectorItem, id: string) =>
    lookOf(item.clip, "adjust", kinds)?.params[id]?.value ?? undefined;
  const isSet = (id: string) =>
    targets.some((item) => {
      const value = stored(item, id);
      return Array.isArray(value) && value.length > 0;
    });
  const [first] = targets;
  const points = shownPoints(domain, first && stored(first, param.id));
  const mixed = targets.some(
    (item) => JSON.stringify(shownPoints(domain, stored(item, param.id))) !== JSON.stringify(points),
  );

  const ids = targets.map((item) => item.clip.id);
  const sender = lookParamSender(ids, "adjust", param.id);
  const send = (value: readonly ControlPoint[], phase: Parameters<typeof sender>[1]) =>
    sender(storedPoints(domain, value), phase);
  const name = localized(param.name, locale);
  const percent = (value: number) => Math.round(value * 100);
  /** The value under a point: an output level, or a change from -100 to 100. */
  const amount = (y: number) => (domain === "tone" ? percent(y) : percent(y * 2 - 1));

  /** "25 → 14", or "120° → 60" on a hue curve. */
  const reading = ({ x, y }: ControlPoint) =>
    tc.pointValue(domain === "hue" ? `${Math.round(x * 360)}°` : String(percent(x)), amount(y));

  const add = (at: { x: number; y: number } | null) => {
    const added = at
      ? insertPoint(domain, points, at.x, at.y)
      : insertPoint(domain, points, widestGap(points));
    return added && { value: added.points, index: added.index };
  };

  return (
    <div className="flex flex-col gap-1.5">
      <div role="group" aria-label={tc.choose} className="flex flex-wrap gap-1">
        {params.map((p) => (
          <Button
            key={p.id}
            size="xs"
            variant={p.id === param.id ? "secondary" : "ghost"}
            aria-pressed={p.id === param.id}
            title={localized(p.name, locale)}
            data-testid={`inspector-adjust-curve-${p.id}`}
            data-set={isSet(p.id)}
            onClick={() => setChosen(p.id)}
          >
            {isShort(p.id) ? tc.short[p.id] : localized(p.name, locale)}
            {isSet(p.id) && <span aria-label={tc.changed} className="size-1.5 rounded-full bg-primary" />}
          </Button>
        ))}
      </div>
      <div className="flex items-center justify-between gap-2 text-xs text-muted-foreground">
        <span>{mixed ? `${name} (${t.inspector.mixed})` : name}</span>
        <Button
          size="icon-xs"
          variant="ghost"
          aria-label={tc.reset(name)}
          title={tc.reset(name)}
          disabled={disabled || !isSet(param.id)}
          data-testid="inspector-adjust-curve-reset"
          onClick={() => void beginGesture(sender).commit([])}
        >
          <RotateCcw aria-hidden />
        </Button>
      </div>
      {/* A drag on clips without `adjust` adds a neutral one first, so its updates have a target. */}
      <div className="flex flex-wrap gap-1.5" onPointerDownCapture={() => !disabled && ensureAdjust(ids)}>
        <PointGraph<readonly ControlPoint[]>
          // Another curve is another graph: focus and open drags do not carry over.
          key={param.id}
          points={points.map((point, index) => ({
            ...point,
            label: tc.point(index + 1, points.length),
            min: domain === "tone" ? 0 : -100,
            max: 100,
            value: amount(point.y),
            valueText: reading(point),
            readout: reading(point),
            vertical: false,
          }))}
          label={name}
          testId="adjust-curve"
          className={domain === "tone" ? "aspect-square" : "h-32"}
          disabled={disabled}
          send={send}
          drag={(index, dx, dy) => {
            const point = points[index];
            if (!point) return points;
            // A sideways drag keeps the exact height.
            const move = dy === 0 ? movePoint : dragPoint;
            return move(domain, points, index, point.x + dx, point.y + dy);
          }}
          nudge={(index, key, fine) => nudgePoint(domain, points, index, key, fine)}
          remove={(index) => removePoint(domain, points, index)}
          add={add}
          full={points.length >= CURVE_MAX_POINTS}
          hint={tc.hint}
          addLabel={tc.addPoint}
          overlay={
            <div
              aria-hidden
              className={cn(
                "pointer-events-none absolute inset-x-0 -bottom-2 h-1 rounded-full",
                AXES[domain],
              )}
            />
          }
        >
          {[0, 0.25, 0.5, 0.75, 1].map((at) => (
            <path
              key={at}
              d={`M 0 ${at * VIEW} H ${VIEW} M ${at * VIEW} 0 V ${VIEW}`}
              vectorEffect="non-scaling-stroke"
              className="fill-none stroke-border"
            />
          ))}
          <path
            d={curvePath(domain, [], VIEW)}
            vectorEffect="non-scaling-stroke"
            strokeDasharray="4 3"
            className="fill-none stroke-muted-foreground"
          />
          <path
            d={curvePath(domain, points, VIEW)}
            vectorEffect="non-scaling-stroke"
            strokeWidth={2}
            data-testid="adjust-curve-line"
            className={cn("fill-none", STROKES[param.id] ?? "stroke-primary")}
          />
        </PointGraph>
      </div>
    </div>
  );
}
