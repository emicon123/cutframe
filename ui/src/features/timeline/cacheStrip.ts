/**
 * The strip along the bottom of the ruler that marks the heavy parts of the timeline: not
 * rendered, being rendered, or ready for smooth playback (design `performance.md` §7).
 */
import type { RenderCacheRange, RenderCacheState } from "@/bindings";
import type { ShownRenderCache } from "@/stores/renderCacheStore";

import { RULER_HEIGHT, timeToX, type Viewport } from "./geometry";

export const CACHE_STRIP_HEIGHT = 3;
/** Parts shorter than this on screen are still drawn this wide. */
export const MIN_CACHE_BAR_WIDTH = 2;
/** Opacity while the timeline was edited after the ranges were computed. */
export const STALE_CACHE_ALPHA = 0.4;

export type CacheBar = { x: number; width: number; state: RenderCacheState };

/** The bars in view, on whole pixels, so neighbouring ranges meet without a gap or overlap. */
export function cacheBars(
  ranges: readonly RenderCacheRange[],
  viewport: Viewport,
  width: number,
): CacheBar[] {
  const viewEnd = viewport.scroll + width * viewport.flicksPerPixel;
  const bars: CacheBar[] = [];
  for (const { start, end, state } of ranges) {
    if (start >= viewEnd) break;
    if (end <= viewport.scroll) continue;
    const x = Math.max(0, Math.round(timeToX(start, viewport)));
    const right = Math.min(width, Math.round(timeToX(end, viewport)));
    bars.push({ x, width: Math.max(MIN_CACHE_BAR_WIDTH, right - x), state });
  }
  return bars;
}

/** The state drawn at `x`, `null` where nothing is heavy. */
export function cacheStateAt(
  ranges: readonly RenderCacheRange[],
  viewport: Viewport,
  width: number,
  x: number,
): RenderCacheState | null {
  // Later bars are drawn over earlier ones.
  const bar = cacheBars(ranges, viewport, width).findLast((b) => x >= b.x && x < b.x + b.width);
  return bar?.state ?? null;
}

export function drawCacheStrip(
  ctx: CanvasRenderingContext2D,
  { ranges, stale }: ShownRenderCache,
  viewport: Viewport,
  width: number,
  colors: Record<RenderCacheState, string>,
) {
  const bars = cacheBars(ranges, viewport, width);
  if (bars.length === 0) return;
  ctx.globalAlpha = stale ? STALE_CACHE_ALPHA : 1;
  for (const bar of bars) {
    ctx.fillStyle = colors[bar.state];
    ctx.fillRect(bar.x, RULER_HEIGHT - CACHE_STRIP_HEIGHT, bar.width, CACHE_STRIP_HEIGHT);
  }
  ctx.globalAlpha = 1;
}
