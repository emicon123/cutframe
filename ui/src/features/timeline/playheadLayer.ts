/**
 * The playhead, on a narrow canvas of its own above the timeline's: it moves and animates every
 * frame while the timeline plays, and the lanes below are not drawn again for it. No React in here.
 *
 * Playing, blue sparks gather through the roots, its foot glows, and gold sparks run up the line (all
 * the other way in reverse) while the roots sway.
 * The line itself never bends: it marks an exact time. Paused, all of it settles and stands still.
 * It also moves with Windows' animation effects off (`prefers-reduced-motion`), on purpose: the owner
 * works that way and asked for it, and it is small and only runs beside a playing video.
 */
import { timeToX, type Viewport } from "./geometry";
import type { TimelineTheme } from "./renderer";

/** Half the width of the playhead's triangle cap, and its height. */
const CAP_HALF = 7;
const CAP_HEIGHT = 12;
/** The "roots" at the playhead's foot: half their width and their height. */
const ROOTS_HALF = 60;
const ROOTS_HEIGHT = 30;
/** How far the roots' feet sway at full energy. */
const SWAY = 8;
/** Half the width of the layer: the roots, their sway and the glow. */
const LAYER_HALF = ROOTS_HALF + SWAY + 12;

/** Sparks: px per second, the least distance between two, tail length, and the run along the roots. */
const SPARK_SPEED = 190;
const SPARK_SPACING = 190;
const SPARK_TAIL = 64;
const ROOT_RUN = 150;
/** Beads in a spark's tail, in the roots and on the line. */
const ROOT_BEADS = 4;
const LINE_BEADS = 8;
/** The glowing foot of the line: how far it reaches below and above where the roots meet. */
const CORE_BELOW = 14;
const CORE_ABOVE = 56;
/** How long the motion takes to come up after Play and to settle after a pause. */
const RISE_MS = 350;
const SETTLE_MS = 600;
/** Longest step of the animation clock, so a late frame never makes the sparks jump. */
const MAX_STEP_MS = 100;

/** What moves: `energy` 0 (still) to 1, the sway's clock in seconds, the sparks' travel in px. */
export type PlayheadMotion = { energy: number; seconds: number; travel: number };

export const STILL: PlayheadMotion = { energy: 0, seconds: 0, travel: 0 };

/** The motion `elapsed` ms later; `rate` is the playback rate, 0 while paused. */
export function advanceMotion(motion: PlayheadMotion, rate: number, elapsed: number): PlayheadMotion {
  const step = Math.min(Math.max(0, elapsed), MAX_STEP_MS);
  const energy =
    rate === 0 ? Math.max(0, motion.energy - step / SETTLE_MS) : Math.min(1, motion.energy + step / RISE_MS);
  return {
    energy,
    seconds: motion.seconds + step / 1000,
    travel: motion.travel + (Math.sign(rate) * SPARK_SPEED * step) / 1000,
  };
}

/** Where the sparks are on their way from the feet of the roots (0) past the top of the line. */
export function sparkDistances(travel: number, height: number): number[] {
  const way = ROOT_RUN + height + SPARK_TAIL;
  const count = Math.max(1, Math.floor(way / SPARK_SPACING));
  return Array.from({ length: count }, (_, i) => {
    const distance = (travel + (i * way) / count) % way;
    return distance < 0 ? distance + way : distance;
  });
}

type Point = readonly [x: number, y: number];
/** A Bézier curve from the line to a foot. */
type Root = { side: -1 | 1; points: readonly [Point, Point, Point, Point] };

/** The four roots of a line at `x`. At energy 0 they are the still figure. */
export function rootCurves(x: number, height: number, { energy, seconds }: PlayheadMotion): Root[] {
  const top = height - ROOTS_HEIGHT;
  const sway = (phase: number) => energy * SWAY * Math.sin(seconds * 2.6 + phase);
  return ([-1, 1] as const).flatMap((side): Root[] => {
    const outer = sway(side);
    const inner = sway(side + 1.7);
    return [
      {
        side,
        points: [
          [x, top],
          [x, top + 18],
          [x + side * 30 - outer * 0.6, top + 12 + outer * 0.5],
          [x + side * ROOTS_HALF + outer, height],
        ],
      },
      {
        side,
        points: [
          [x, top + 8],
          [x + side * 3, top + 20],
          [x + side * 18 - inner * 0.5, top + 22],
          [x + side * 32 + inner * 0.8, height],
        ],
      },
    ];
  });
}

function pointOn([a, b, c, d]: Root["points"], t: number): Point {
  const u = 1 - t;
  const at = (i: 0 | 1) => u ** 3 * a[i] + 3 * u * u * t * b[i] + 3 * u * t * t * c[i] + t ** 3 * d[i];
  return [at(0), at(1)];
}

/** Where the playhead line is drawn, on a whole pixel; `null` while it is out of view. */
export function playheadX(time: number, viewport: Viewport, width: number): number | null {
  const x = Math.round(timeToX(time, viewport)) + 0.5;
  return x >= 0 && x <= width ? x : null;
}

/** The classic theme's playhead: a 1px line with a flag on top. */
function drawPlainPlayhead(ctx: CanvasRenderingContext2D, x: number, height: number, theme: TimelineTheme) {
  ctx.strokeStyle = theme.playhead;
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.moveTo(x, 0);
  ctx.lineTo(x, height);
  ctx.stroke();
  ctx.fillStyle = theme.playhead;
  ctx.beginPath();
  ctx.moveTo(x - 6, 0);
  ctx.lineTo(x + 6, 0);
  ctx.lineTo(x + 6, 8);
  ctx.lineTo(x, 14);
  ctx.lineTo(x - 6, 8);
  ctx.closePath();
  ctx.fill();
}

/**
 * The playhead (task 1340): a 1.5px line from gold to cyan with a soft glow, a gold downward
 * triangle on top and thin roots at the bottom, cyan to the left and gold to the right. The roots
 * and the foot of the line fade out.
 */
function drawPlayhead(
  ctx: CanvasRenderingContext2D,
  x: number,
  height: number,
  theme: TimelineTheme,
  motion: PlayheadMotion,
  reverse: boolean,
) {
  ctx.save();
  const line = ctx.createLinearGradient(0, 0, 0, height);
  line.addColorStop(0, theme.playhead);
  line.addColorStop(Math.max(0, 1 - ROOTS_HEIGHT / Math.max(1, height)), theme.playheadEnd);
  line.addColorStop(1, theme.playheadEndFade);
  ctx.shadowColor = theme.playheadGlow;
  ctx.shadowBlur = 8;
  ctx.strokeStyle = line;
  ctx.lineWidth = 1.5;
  ctx.beginPath();
  ctx.moveTo(x, 0);
  ctx.lineTo(x, height);
  ctx.stroke();
  ctx.fillStyle = theme.playhead;
  ctx.beginPath();
  ctx.moveTo(x - CAP_HALF, 0);
  ctx.lineTo(x + CAP_HALF, 0);
  ctx.lineTo(x, CAP_HEIGHT);
  ctx.closePath();
  ctx.fill();

  ctx.shadowBlur = 0;
  ctx.globalAlpha = 0.65;
  ctx.lineWidth = 1;
  const roots = rootCurves(x, height, motion);
  for (const { side, points } of roots) {
    const [from, c1, c2, to] = points;
    // Only sketched: each root thins out to nothing before its foot.
    const fade = ctx.createLinearGradient(x, 0, to[0], 0);
    fade.addColorStop(0.2, side < 0 ? theme.playheadEnd : theme.playhead);
    fade.addColorStop(0.9, side < 0 ? theme.playheadEndFade : theme.playheadFade);
    ctx.strokeStyle = fade;
    ctx.beginPath();
    ctx.moveTo(...from);
    ctx.bezierCurveTo(...c1, ...c2, ...to);
    ctx.stroke();
  }
  if (motion.energy > 0) drawSparks(ctx, x, height, theme, motion, roots, reverse);
  ctx.restore();
}

function drawSparks(
  ctx: CanvasRenderingContext2D,
  x: number,
  height: number,
  theme: TimelineTheme,
  { energy, seconds, travel }: PlayheadMotion,
  roots: Root[],
  reverse: boolean,
) {
  const dot = ([cx, cy]: Point, rx: number, ry: number) => {
    ctx.beginPath();
    ctx.ellipse(cx, cy, rx, ry, 0, 0, Math.PI * 2);
    ctx.fill();
  };
  const junction = height - ROOTS_HEIGHT;
  // The hot foot of the line, where the roots meet.
  const core = ctx.createLinearGradient(0, junction + CORE_BELOW, 0, junction - CORE_ABOVE);
  core.addColorStop(0, theme.playheadCoreFade);
  core.addColorStop(0.25, theme.playheadCore);
  core.addColorStop(1, theme.playheadCoreFade);
  ctx.globalAlpha = energy * (0.75 + 0.25 * Math.sin(seconds * 4));
  ctx.shadowColor = theme.playheadCore;
  ctx.shadowBlur = 12;
  ctx.strokeStyle = core;
  ctx.lineWidth = 3;
  ctx.beginPath();
  ctx.moveTo(x, junction + CORE_BELOW);
  ctx.lineTo(x, junction - CORE_ABOVE);
  ctx.stroke();

  const behind = reverse ? -1 : 1;
  for (const distance of sparkDistances(travel, height)) {
    if (distance < ROOT_RUN) {
      // Blue sparks from the feet to the line, brighter on the way.
      const way = distance / ROOT_RUN;
      ctx.fillStyle = theme.playheadRootSpark;
      ctx.shadowColor = theme.playheadRootGlow;
      ctx.shadowBlur = 10;
      for (const { points } of roots) {
        for (let i = 0; i < ROOT_BEADS; i++) {
          const at = way - behind * i * 0.07;
          if (at < 0 || at > 1) continue;
          ctx.globalAlpha = energy * at * (1 - i / ROOT_BEADS);
          dot(pointOn(points, 1 - at), 1.6 - i * 0.25, 1.6 - i * 0.25);
        }
      }
      continue;
    }
    // A gold spark on the line, with a tail and a strand of beads winding round it.
    const y = junction - (distance - ROOT_RUN);
    const end = y + behind * SPARK_TAIL;
    ctx.globalAlpha = energy;
    ctx.shadowColor = theme.playheadGlow;
    ctx.shadowBlur = 10;
    const tail = ctx.createLinearGradient(0, y, 0, end);
    tail.addColorStop(0, theme.playheadSpark);
    tail.addColorStop(1, theme.playheadFade);
    ctx.strokeStyle = tail;
    ctx.lineWidth = 2.5;
    ctx.beginPath();
    ctx.moveTo(x, y);
    ctx.lineTo(x, end);
    ctx.stroke();
    ctx.fillStyle = theme.playheadSpark;
    dot([x, y], 2, 4);
    ctx.fillStyle = theme.playhead;
    for (let i = 1; i <= LINE_BEADS; i++) {
      const fade = 1 - i / (LINE_BEADS + 1);
      const beadY = y + behind * i * 9;
      ctx.globalAlpha = energy * fade;
      dot([x + Math.sin(beadY * 0.09) * (2 + i * 0.5), beadY], 0.6 + fade * 0.7, 0.6 + fade * 0.7);
    }
  }
}

export type PlayheadFrame = {
  /** From `playheadX`. */
  x: number | null;
  height: number;
  theme: TimelineTheme;
  /** The playback rate, 0 while paused. */
  rate: number;
  /** `performance.now()`. */
  now: number;
};

/** Draws the playhead onto `canvas`, which it also sizes and moves. */
export function createPlayheadLayer(canvas: HTMLCanvasElement) {
  const ctx = canvas.getContext("2d");
  let motion = STILL;
  let reverse = false;
  let last = 0;
  let drawn: { x: number | null; height: number; theme: TimelineTheme; dpr: number } | null = null;

  return {
    /** Draws if anything changed; whether the motion still needs the next frame. */
    draw({ x, height, theme, rate, now }: PlayheadFrame): boolean {
      const before = motion.energy;
      const plain = theme.playheadShape === "plain";
      motion = plain ? STILL : advanceMotion(motion, rate, now - last);
      last = now;
      if (rate !== 0) reverse = rate < 0;
      const moving = motion.energy > 0;
      const dpr = window.devicePixelRatio;
      const same = drawn?.x === x && drawn.height === height && drawn.theme === theme && drawn.dpr === dpr;
      if (!ctx || (same && !moving && before === 0)) return moving;

      canvas.style.visibility = x === null ? "hidden" : "visible";
      if (x !== null) {
        const width = Math.round(LAYER_HALF * 2 * dpr);
        const pixelHeight = Math.round(height * dpr);
        // Setting a size clears the canvas and its memory, so only when it changed.
        if (canvas.width !== width || canvas.height !== pixelHeight) {
          canvas.width = width;
          canvas.height = pixelHeight;
          canvas.style.width = `${width / dpr}px`;
          canvas.style.height = `${pixelHeight / dpr}px`;
        }
        // On a whole device pixel, so the browser never resamples the layer.
        const left = Math.round((x - LAYER_HALF) * dpr) / dpr;
        canvas.style.transform = `translateX(${left}px)`;
        ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
        ctx.clearRect(0, 0, width / dpr, height);
        if (plain) drawPlainPlayhead(ctx, x - left, height, theme);
        else drawPlayhead(ctx, x - left, height, theme, motion, reverse);
      }
      drawn = { x, height, theme, dpr };
      return moving;
    },
  };
}
