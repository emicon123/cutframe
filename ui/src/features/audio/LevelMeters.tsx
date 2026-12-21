/**
 * Level meter widgets (F2.82). They subscribe to `meters` with a ref callback and write their
 * size and colour straight into the DOM, so playback never re-renders React.
 */
import { useMemo } from "react";

import type { TrackId } from "@/bindings";
import { t } from "@/i18n";
import { cn } from "@/lib/utils";

import {
  MASTER_LEFT,
  MASTER_RIGHT,
  type MeterChannel,
  meterFraction,
  meters,
  METER_TICKS_DB,
  type ReductionMeter,
  reductionFraction,
  trackMeterKey,
} from "./meters";

/** Above this the bar turns to the warning colour. */
const HOT_DB = -6;

type Axis = "x" | "y";

/** A ref callback that keeps a bar element (`[data-meter-fill]`, `[data-meter-hold]`) in step. */
function bindBar(key: string, axis: Axis) {
  return (element: HTMLElement | null) => {
    if (!element) return;
    const fill = element.querySelector<HTMLElement>("[data-meter-fill]");
    const hold = element.querySelector<HTMLElement>("[data-meter-hold]");
    return meters.subscribe(key, (channel: MeterChannel) => {
      const level = meterFraction(channel.level);
      const peak = meterFraction(channel.hold);
      if (fill) {
        fill.style.transform = axis === "x" ? `scaleX(${level})` : `scaleY(${level})`;
        fill.dataset.hot = channel.level > HOT_DB ? "true" : "false";
      }
      if (hold) {
        hold.style[axis === "x" ? "left" : "bottom"] = `${peak * 100}%`;
        hold.style.opacity = peak > 0 ? "1" : "0";
      }
      element.dataset.clipped = channel.clipped ? "true" : "false";
    });
  };
}

const FILL = "absolute inset-0 bg-success data-[hot=true]:bg-warning";

/** A horizontal meter of any channel, e.g. the Voiceover panel's input level. */
export function HorizontalMeter({
  meterKey,
  label,
  className,
}: {
  meterKey: string;
  label: string;
  className?: string;
}) {
  const ref = useMemo(() => bindBar(meterKey, "x"), [meterKey]);
  return (
    <div
      ref={ref}
      role="img"
      aria-label={label}
      className={cn("relative h-2 overflow-hidden rounded-sm bg-muted", className)}
      data-testid={`meter-${meterKey}`}
    >
      <div data-meter-fill className={cn(FILL, "origin-left")} style={{ transform: "scaleX(0)" }} />
      <div data-meter-hold className="absolute inset-y-0 w-px -translate-x-px bg-foreground opacity-0" />
    </div>
  );
}

/** The thin meter along the bottom of a track header (tracks with sound). */
export function TrackMeter({ track }: { track: TrackId }) {
  const ref = useMemo(() => bindBar(trackMeterKey(track), "x"), [track]);
  return (
    <div
      ref={ref}
      aria-hidden
      className="pointer-events-none absolute inset-x-0 bottom-0 h-[3px] overflow-hidden bg-muted"
      data-testid={`track-meter-${track}`}
    >
      <div data-meter-fill className={cn(FILL, "origin-left")} style={{ transform: "scaleX(0)" }} />
      <div data-meter-hold className="absolute inset-y-0 w-px -translate-x-px bg-foreground opacity-0" />
    </div>
  );
}

/** One vertical channel of the master meter. */
function MasterChannel({ meterKey }: { meterKey: string }) {
  const ref = useMemo(() => bindBar(meterKey, "y"), [meterKey]);
  return (
    <div ref={ref} className="relative h-full w-1.5 overflow-hidden rounded-sm bg-muted">
      <div data-meter-fill className={cn(FILL, "origin-bottom")} style={{ transform: "scaleY(0)" }} />
      <div data-meter-hold className="absolute inset-x-0 h-px translate-y-px bg-foreground opacity-0" />
    </div>
  );
}

/** A ref callback that lights the clip light while either master channel clipped. */
function bindClipLight(element: HTMLElement | null) {
  if (!element) return;
  const update = () => {
    const clipped = meters.get(MASTER_LEFT).clipped || meters.get(MASTER_RIGHT).clipped;
    element.dataset.clipped = clipped ? "true" : "false";
  };
  const stops = [meters.subscribe(MASTER_LEFT, update), meters.subscribe(MASTER_RIGHT, update)];
  return () => {
    for (const stop of stops) stop();
  };
}

/** The limiter's gain reduction, e.g. "2.1" for 2.1 dB (shown as "Limiter: −2.1 dB"). */
export function formatReduction(db: number): string {
  return t.timeline.limiterReduction(db >= 0.05 ? `−${db.toFixed(1)}` : "0.0");
}

/** A ref callback that keeps the limiter's reduction bar (`[data-meter-fill]`) in step. */
function bindReduction(element: HTMLElement | null) {
  if (!element) return;
  const fill = element.querySelector<HTMLElement>("[data-meter-fill]");
  return meters.subscribeReduction((meter: ReductionMeter) => {
    if (fill) fill.style.transform = `scaleY(${reductionFraction(meter.db)})`;
    element.title = formatReduction(meter.db);
    element.dataset.reduction = meter.db.toFixed(1);
  });
}

/** The stereo master meter with its dB scale and clip light (click resets it). */
export function MasterMeter() {
  return (
    <div className="flex min-h-0 flex-1 flex-col items-center gap-1 py-1" aria-label={t.timeline.masterLevel}>
      <button
        ref={bindClipLight}
        type="button"
        data-clipped="false"
        title={t.timeline.clipping}
        aria-label={t.timeline.clipping}
        data-testid="master-clip-light"
        className="size-2.5 shrink-0 rounded-full bg-muted focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none data-[clipped=true]:bg-destructive"
        onClick={() => meters.clearClip([MASTER_LEFT, MASTER_RIGHT])}
      />
      <div className="relative flex min-h-0 w-full flex-1 justify-center gap-0.5">
        <MasterChannel meterKey={MASTER_LEFT} />
        <MasterChannel meterKey={MASTER_RIGHT} />
        {/* Gain reduction hangs from the top: 0 at the top edge, −12 dB at the bottom. */}
        <div
          ref={bindReduction}
          className="relative h-full w-0.5 overflow-hidden"
          data-testid="master-limiter-reduction"
        >
          <div
            data-meter-fill
            className="absolute inset-0 origin-top bg-limiter"
            style={{ transform: "scaleY(0)" }}
          />
        </div>
        <div aria-hidden className="pointer-events-none absolute inset-y-0 right-0 w-1">
          {METER_TICKS_DB.map((db) => (
            <span
              key={db}
              className="absolute right-0 h-px w-1 bg-muted-foreground"
              style={{ bottom: `${meterFraction(db) * 100}%` }}
              title={t.timeline.meterTick(db)}
            />
          ))}
        </div>
      </div>
    </div>
  );
}
