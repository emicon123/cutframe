/**
 * Direct manipulation in the preview (F1.64-F1.66, preview-manipulation.md §6): hit-testing and
 * drag values as pure view math on the layout the engine publishes (`previewLayout`).
 *
 * Every point is in preview-window pixels (physical, origin at the top left of the preview area,
 * `y` down), the space of `PreviewLayout`. Nothing here rebuilds a transform: moves divide by the
 * canvas rectangle (one canvas width / height is the unit of `position`), scale and rotation
 * measure the pointer against the published pivot and the layer's own axes from its corners.
 */
import {
  CLIP_SCALE_MAX,
  CLIP_SCALE_MIN,
  type ClipId,
  type PreviewGuide_Deserialize,
  type PreviewLayout,
} from "@/bindings";
import { normalizeMask, type ScreenMask } from "@/features/compositing/mask";
import type { ScreenFace } from "@/features/tracking/faceChoice";
import { normalizeRegion, type ScreenRegion } from "@/features/tracking/regionDraw";

export type Point = { x: number; y: number };
export type Box = { x: number; y: number; width: number; height: number };
/** Axis-aligned bounds in window pixels. */
export type Bounds = { left: number; top: number; right: number; bottom: number };

export type ScreenLayer = {
  clip: ClipId;
  /** Images of the source's top left, top right, bottom right, bottom left. */
  corners: readonly [Point, Point, Point, Point];
  pivot: Point;
  locked: boolean;
};

/** `PreviewLayout` with finite numbers only (JSON turns a non-finite `f32` into `null`). */
export type ScreenLayout = {
  canvasRect: Box;
  /** Bottom to top. */
  layers: readonly ScreenLayer[];
  handles: { clip: ClipId; rotate: Point } | null;
  /** The handles of the mask the inspector edits (task 0560), when its clip is the handle clip. */
  mask: ScreenMask | null;
  /** The source-UV mapping of the clip the tracking box is drawn on (task 0766); absent: none. */
  region?: ScreenRegion | null;
  /** The boxes of the faces to choose from (task 0775); absent: none. */
  faces?: readonly ScreenFace[];
};

export const EMPTY_LAYOUT: ScreenLayout = {
  canvasRect: { x: 0, y: 0, width: 0, height: 0 },
  layers: [],
  handles: null,
  mask: null,
};

/** Hit radius of the corner and rotation handles, in CSS pixels. */
export const HANDLE_RADIUS = 8;
/** Snapping distance of a move, in CSS pixels (like the timeline's §6.2). */
export const SNAP_DISTANCE = 6;
/** Shift during a rotation: steps of this many degrees. */
export const ROTATION_STEP = 15;

type MaybePoint = { x: number | null; y: number | null };

function point(raw: MaybePoint): Point | null {
  const { x, y } = raw;
  return x !== null && y !== null && Number.isFinite(x) && Number.isFinite(y) ? { x, y } : null;
}

/** The layout as the UI uses it: a layer or handle with a non-finite coordinate is dropped. */
export function normalizeLayout(raw: PreviewLayout): ScreenLayout {
  const rect = raw.canvasRect;
  const values = [rect.x, rect.y, rect.width, rect.height];
  const canvasRect = values.every((v) => v !== null && Number.isFinite(v))
    ? { x: rect.x ?? 0, y: rect.y ?? 0, width: rect.width ?? 0, height: rect.height ?? 0 }
    : EMPTY_LAYOUT.canvasRect;
  const layers: ScreenLayer[] = [];
  for (const layer of raw.layers) {
    const [a, b, c, d] = layer.corners.map(point);
    const pivot = point(layer.pivot);
    if (a && b && c && d && pivot)
      layers.push({ clip: layer.clip, corners: [a, b, c, d], pivot, locked: layer.locked });
  }
  const rotate = raw.handles ? point(raw.handles.rotate) : null;
  const handles = raw.handles && rotate ? { clip: raw.handles.clip, rotate } : null;
  const mask = handles ? normalizeMask(raw.mask) : null;
  const faces: ScreenFace[] = [];
  for (const face of raw.faces) {
    const [a, b, c, d] = face.corners.map(point);
    if (a && b && c && d) faces.push({ region: face.region, corners: [a, b, c, d] });
  }
  return { canvasRect, layers, handles, mask, region: normalizeRegion(raw.region), faces };
}

/** A pointer position in window pixels: relative to the preview area, times `devicePixelRatio`. */
export function toWindow(
  client: { clientX: number; clientY: number },
  area: { left: number; top: number },
  dpr: number,
): Point {
  return { x: (client.clientX - area.left) * dpr, y: (client.clientY - area.top) * dpr };
}

const sub = (a: Point, b: Point): Point => ({ x: a.x - b.x, y: a.y - b.y });
const dot = (a: Point, b: Point) => a.x * b.x + a.y * b.y;
const cross = (a: Point, b: Point) => a.x * b.y - a.y * b.x;
const length = (a: Point) => Math.hypot(a.x, a.y);

function unit(a: Point): Point | null {
  const len = length(a);
  return len > 1e-9 ? { x: a.x / len, y: a.y / len } : null;
}

/** `p` inside (or on the edge of) the convex quad, in either winding (a flip reverses it). */
export function insideQuad(corners: readonly Point[], p: Point): boolean {
  let sign = 0;
  for (let i = 0; i < corners.length; i++) {
    const a = corners[i];
    const b = corners[(i + 1) % corners.length];
    if (!a || !b) return false;
    const side = cross(sub(b, a), sub(p, a));
    if (side === 0) continue;
    const s = Math.sign(side);
    if (sign === 0) sign = s;
    else if (s !== sign) return false;
  }
  // A degenerate quad (zero area) contains nothing.
  return sign !== 0;
}

/**
 * The layer a press at `p` acts on: a selected layer under the pointer wins (so a press inside
 * the selected layer acts on it even under another one), otherwise the top-most layer.
 */
export function hitLayer(layout: ScreenLayout, p: Point, selected: readonly ClipId[]): ScreenLayer | null {
  let top: ScreenLayer | null = null;
  for (let i = layout.layers.length - 1; i >= 0; i--) {
    const layer = layout.layers[i];
    if (!layer || !insideQuad(layer.corners, p)) continue;
    if (selected.includes(layer.clip)) return layer;
    top ??= layer;
  }
  return top;
}

export type HandleHit =
  { kind: "corner"; index: 0 | 1 | 2 | 3; layer: ScreenLayer } | { kind: "rotate"; layer: ScreenLayer };

const CORNERS = [0, 1, 2, 3] as const;

/** The handle under `p` (within `HANDLE_RADIUS` CSS px): the rotation handle, else the nearest corner. */
export function hitHandle(layout: ScreenLayout, p: Point, dpr: number): HandleHit | null {
  const handles = layout.handles;
  if (!handles) return null;
  const layer = layout.layers.find((l) => l.clip === handles.clip);
  if (!layer || layer.locked) return null;
  const radius = HANDLE_RADIUS * dpr;
  if (length(sub(p, handles.rotate)) <= radius) return { kind: "rotate", layer };
  let best: { index: 0 | 1 | 2 | 3; distance: number } | null = null;
  for (const index of CORNERS) {
    const distance = length(sub(p, layer.corners[index]));
    if (distance <= radius && (!best || distance < best.distance)) best = { index, distance };
  }
  return best ? { kind: "corner", index: best.index, layer } : null;
}

/** The resize cursor of a corner, by its on-screen diagonal through the pivot. */
export function cornerCursor(layer: ScreenLayer, index: 0 | 1 | 2 | 3): "nwse-resize" | "nesw-resize" {
  const d = sub(layer.corners[index], layer.pivot);
  return d.x * d.y >= 0 ? "nwse-resize" : "nesw-resize";
}

export function boundsOf(corners: readonly Point[]): Bounds {
  const xs = corners.map((c) => c.x);
  const ys = corners.map((c) => c.y);
  return { left: Math.min(...xs), top: Math.min(...ys), right: Math.max(...xs), bottom: Math.max(...ys) };
}

/** Shift during a move: keeps the larger axis of the drag only. */
export function lockAxis(delta: Point): Point {
  return Math.abs(delta.x) >= Math.abs(delta.y) ? { x: delta.x, y: 0 } : { x: 0, y: delta.y };
}

/** The position after dragging by `delta` window pixels: one canvas width / height per unit. */
export function movedPosition(start: Point, delta: Point, canvasRect: Box): Point {
  if (canvasRect.width <= 0 || canvasRect.height <= 0) return start;
  return { x: start.x + delta.x / canvasRect.width, y: start.y + delta.y / canvasRect.height };
}

const clampMagnitude = (value: number, magnitude: number) =>
  (value < 0 ? -1 : 1) * Math.min(CLIP_SCALE_MAX, Math.max(CLIP_SCALE_MIN, magnitude));

/**
 * A corner drag without Shift: both axes by the ratio of the pointer's distance from the pivot,
 * the factor clamped so each axis stays within `CLIP_SCALE_MIN..=CLIP_SCALE_MAX` in size (signs,
 * i.e. mirroring, kept).
 */
export function uniformScale(start: Point, pivot: Point, p0: Point, p: Point): Point {
  const from = length(sub(p0, pivot));
  if (from < 1e-6) return start;
  const ax = Math.abs(start.x);
  const ay = Math.abs(start.y);
  if (ax === 0 || ay === 0) return start;
  const low = Math.max(CLIP_SCALE_MIN / ax, CLIP_SCALE_MIN / ay);
  const high = Math.min(CLIP_SCALE_MAX / ax, CLIP_SCALE_MAX / ay);
  const k = Math.min(high, Math.max(low, length(sub(p, pivot)) / from));
  return { x: start.x * k, y: start.y * k };
}

/** One axis of a free scale: a ratio at or below zero (through the pivot) stops at the minimum. */
function axisScale(start: number, pivot: Point, axis: Point | null, p0: Point, p: Point): number {
  if (!axis) return start;
  const from = dot(sub(p0, pivot), axis);
  if (Math.abs(from) < 1e-6) return start;
  const ratio = dot(sub(p, pivot), axis) / from;
  return clampMagnitude(start, Math.abs(start) * Math.max(0, ratio));
}

/**
 * A corner drag with Shift: each axis on its own, measured along the layer's local axes
 * (`c1 - c0` for x, `c3 - c0` for y), so it works rotated and flipped. A drag through the pivot
 * never flips the layer (flip is its own property).
 */
export function freeScale(start: Point, layer: ScreenLayer, p0: Point, p: Point): Point {
  const [c0, c1, , c3] = layer.corners;
  return {
    x: axisScale(start.x, layer.pivot, unit(sub(c1, c0)), p0, p),
    y: axisScale(start.y, layer.pivot, unit(sub(c3, c0)), p0, p),
  };
}

/** Degrees of `p` around `pivot`, clockwise on screen (`y` down) like the model's rotation. */
export function angleAround(pivot: Point, p: Point): number {
  return (Math.atan2(p.y - pivot.y, p.x - pivot.x) * 180) / Math.PI;
}

/**
 * The drag angle since the press, continued from `previous` (the last one): `raw` is only known
 * modulo 360, so the turn closest to `previous` is taken and a drag can go round several times.
 */
export function unwrapAngle(previous: number, raw: number): number {
  return raw + 360 * Math.round((previous - raw) / 360);
}

/** The rotation after turning by `delta` degrees; Shift rounds the result to 15° steps. */
export function rotatedValue(start: number, delta: number, steps: boolean): number {
  const value = start + delta;
  // `+ 0` turns -0 into 0.
  return steps ? Math.round(value / ROTATION_STEP) * ROTATION_STEP + 0 : value;
}

/** Lines a moved box can snap to: canvas edges and centre, other layers' edges and centres. */
export type SnapTargets = { xs: readonly number[]; ys: readonly number[] };

const lines = (b: Bounds) => ({
  xs: [b.left, (b.left + b.right) / 2, b.right],
  ys: [b.top, (b.top + b.bottom) / 2, b.bottom],
});

/** The snapping targets of a move of `clip`: the canvas rectangle and every other layer's box. */
export function snapTargets(layout: ScreenLayout, clip: ClipId): SnapTargets {
  const r = layout.canvasRect;
  const xs = [r.x, r.x + r.width / 2, r.x + r.width];
  const ys = [r.y, r.y + r.height / 2, r.y + r.height];
  for (const layer of layout.layers) {
    if (layer.clip === clip) continue;
    const l = lines(boundsOf(layer.corners));
    xs.push(...l.xs);
    ys.push(...l.ys);
  }
  return { xs, ys };
}

/** The offset that snaps the closest candidate within `distance` to a target, or 0. */
function snapAxis(candidates: readonly number[], targets: readonly number[], distance: number): number {
  let best: number | null = null;
  for (const c of candidates)
    for (const t of targets) {
      const d = t - c;
      if (Math.abs(d) <= distance && (best === null || Math.abs(d) < Math.abs(best))) best = d;
    }
  return best ?? 0;
}

/** A guide counts as touched within this many window pixels (float noise). */
const TOUCH = 0.01;

export type SnapResult = { delta: Point; guides: PreviewGuide_Deserialize[] };

/**
 * Snaps a move (preview-manipulation.md §6): the dragged box at the press (`box`, window px)
 * shifted by `delta`, its left / centre / right and top / middle / bottom against `targets`; per
 * axis the closest pair within `distance` window pixels wins. `free` says which axes may move
 * (Shift's axis lock keeps the other one at 0 and unsnapped). The guides are every target the
 * snapped box touches on a snapped axis, in canvas pixels for `setPreviewOverlay`.
 */
export function snapMove(
  box: Bounds,
  delta: Point,
  targets: SnapTargets,
  distance: number,
  free: { x: boolean; y: boolean },
  canvasRect: Box,
  canvasSize: { width: number; height: number },
): SnapResult {
  const shifted = lines({
    left: box.left + delta.x,
    right: box.right + delta.x,
    top: box.top + delta.y,
    bottom: box.bottom + delta.y,
  });
  const dx = free.x ? snapAxis(shifted.xs, targets.xs, distance) : 0;
  const dy = free.y ? snapAxis(shifted.ys, targets.ys, distance) : 0;
  const guides: PreviewGuide_Deserialize[] = [];
  const toCanvasX = (x: number) => ((x - canvasRect.x) * canvasSize.width) / canvasRect.width;
  const toCanvasY = (y: number) => ((y - canvasRect.y) * canvasSize.height) / canvasRect.height;
  const touched = (values: readonly number[], offset: number, targetList: readonly number[]) => {
    const found: number[] = [];
    for (const t of targetList)
      if (
        values.some((v) => Math.abs(v + offset - t) <= TOUCH) &&
        !found.some((f) => Math.abs(f - t) <= TOUCH)
      )
        found.push(t);
    return found;
  };
  if (canvasRect.width > 0 && canvasRect.height > 0) {
    if (free.x)
      for (const x of touched(shifted.xs, dx, targets.xs)) guides.push({ axis: "vertical", x: toCanvasX(x) });
    if (free.y)
      for (const y of touched(shifted.ys, dy, targets.ys))
        guides.push({ axis: "horizontal", y: toCanvasY(y) });
  }
  return { delta: { x: delta.x + dx, y: delta.y + dy }, guides };
}
