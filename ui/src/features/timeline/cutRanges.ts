/** The shade over the spans a panel is about to cut (design `speech-tools.md` §2). */
import type { TimeRange } from "@/bindings";

import { timeToX, type Viewport } from "./geometry";

/** Narrower spans get the shade without the hatch. */
const HATCH_MIN_WIDTH = 6;
const HATCH_STEP = 8;

/** The part of each range in view, at least a pixel wide. */
export function visibleRanges(
  ranges: readonly TimeRange[],
  viewport: Viewport,
  width: number,
): { x: number; w: number }[] {
  return ranges.flatMap(({ start, end }) => {
    const from = timeToX(start, viewport);
    const to = Math.max(timeToX(end, viewport), from + 1);
    if (to <= 0 || from >= width) return [];
    const x = Math.max(0, from);
    return [{ x, w: Math.min(width, to) - x }];
  });
}

/** Shades and hatches `ranges` between `top` and `bottom`. */
export function drawCutRanges(
  ctx: CanvasRenderingContext2D,
  ranges: readonly TimeRange[],
  viewport: Viewport,
  width: number,
  top: number,
  bottom: number,
  color: string,
): void {
  const height = bottom - top;
  if (height <= 0) return;
  ctx.save();
  ctx.fillStyle = color;
  ctx.strokeStyle = color;
  ctx.lineWidth = 1.5;
  for (const { x, w } of visibleRanges(ranges, viewport, width)) {
    ctx.globalAlpha = 0.28;
    ctx.fillRect(x, top, w, height);
    if (w < HATCH_MIN_WIDTH) continue;
    ctx.save();
    ctx.beginPath();
    ctx.rect(x, top, w, height);
    ctx.clip();
    ctx.globalAlpha = 0.6;
    ctx.beginPath();
    for (let sx = Math.floor((x - height) / HATCH_STEP) * HATCH_STEP; sx < x + w; sx += HATCH_STEP) {
      ctx.moveTo(sx, bottom);
      ctx.lineTo(sx + height, top);
    }
    ctx.stroke();
    ctx.restore();
  }
  ctx.restore();
}
