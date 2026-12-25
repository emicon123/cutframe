import { describe, expect, it } from "vitest";

import { CLIP_SCALE_MAX, CLIP_SCALE_MIN, type PreviewLayout } from "@/bindings";

import {
  angleAround,
  boundsOf,
  cornerCursor,
  freeScale,
  hitHandle,
  hitLayer,
  insideQuad,
  lockAxis,
  movedPosition,
  normalizeLayout,
  type Point,
  rotatedValue,
  type ScreenLayer,
  type ScreenLayout,
  snapMove,
  snapTargets,
  toWindow,
  uniformScale,
  unwrapAngle,
} from "./manipulate";

/**
 * A layer as the engine publishes it (preview-manipulation.md §5): the corners are
 * `pivot + R(rotation) x F(flip) x (±w/2, ±h/2)`, rotation clockwise on screen (`y` down).
 */
function quad(
  clip: string,
  pivot: Point,
  w: number,
  h: number,
  { rotation = 0, flipX = false, flipY = false, locked = false } = {},
): ScreenLayer {
  const rad = (rotation * Math.PI) / 180;
  const corner = (ux: number, uy: number): Point => {
    const x = ((flipX ? -ux : ux) * w) / 2;
    const y = ((flipY ? -uy : uy) * h) / 2;
    return {
      x: pivot.x + x * Math.cos(rad) - y * Math.sin(rad),
      y: pivot.y + x * Math.sin(rad) + y * Math.cos(rad),
    };
  };
  return { clip, corners: [corner(-1, -1), corner(1, -1), corner(1, 1), corner(-1, 1)], pivot, locked };
}

// A 1920 x 1080 canvas drawn at half size: 960 x 540 window pixels at (20, 10).
const canvasRect = { x: 20, y: 10, width: 960, height: 540 };
const canvasSize = { width: 1920, height: 1080 };
const centre = { x: 500, y: 280 };

const layout = (layers: ScreenLayer[], handles: ScreenLayout["handles"] = null): ScreenLayout => ({
  canvasRect,
  layers,
  handles,
  mask: null,
});

describe("normalizeLayout", () => {
  it("keeps finite layers and drops those with a null coordinate", () => {
    const good = quad("a", centre, 100, 50);
    const raw: PreviewLayout = {
      canvasRect,
      layers: [
        { ...good, corners: [good.corners[0], good.corners[1], good.corners[2], good.corners[3]] },
        {
          clip: "b",
          corners: [{ x: null, y: 0 }, good.corners[1], good.corners[2], good.corners[3]],
          pivot: centre,
          locked: false,
        },
      ],
      handles: { clip: "a", rotate: { x: 1, y: 2 } },
      faces: [
        { region: "f1", corners: good.corners.slice() as never },
        {
          region: "f2",
          corners: [{ x: null, y: 0 }, good.corners[1], good.corners[2], good.corners[3]],
        },
      ],
    };
    const result = normalizeLayout(raw);
    expect(result.layers.map((l) => l.clip)).toEqual(["a"]);
    expect(result.handles).toEqual({ clip: "a", rotate: { x: 1, y: 2 } });
    expect(result.faces?.map((f) => f.region)).toEqual(["f1"]);
    expect(
      normalizeLayout({ ...raw, canvasRect: { x: null, y: 0, width: 1, height: 1 } }).canvasRect.width,
    ).toBe(0);
  });
});

describe("toWindow", () => {
  it("is relative to the preview area, in physical pixels", () => {
    expect(toWindow({ clientX: 110, clientY: 60 }, { left: 10, top: 20 }, 1.5)).toEqual({ x: 150, y: 60 });
  });
});

describe("hit-testing", () => {
  it("tests the rotated quad, not its bounding box", () => {
    const diamond = quad("a", centre, 100, 100, { rotation: 45 });
    expect(insideQuad(diamond.corners, centre)).toBe(true);
    // Inside the axis-aligned bounds, outside the rotated square.
    expect(insideQuad(diamond.corners, { x: centre.x + 60, y: centre.y + 60 })).toBe(false);
    expect(insideQuad(diamond.corners, { x: centre.x + 65, y: centre.y })).toBe(true);
  });

  it("works for a flipped quad (reversed winding)", () => {
    const flipped = quad("a", centre, 100, 50, { flipX: true });
    expect(insideQuad(flipped.corners, { x: centre.x + 40, y: centre.y + 20 })).toBe(true);
    expect(insideQuad(flipped.corners, { x: centre.x + 60, y: centre.y })).toBe(false);
    const both = quad("a", centre, 100, 50, { flipX: true, flipY: true, rotation: 30 });
    expect(insideQuad(both.corners, centre)).toBe(true);
  });

  it("contains nothing in a degenerate quad", () => {
    expect(insideQuad(quad("a", centre, 0, 50).corners, centre)).toBe(false);
  });

  it("picks the top-most layer, but a selected layer under the pointer wins", () => {
    const bottom = quad("bottom", centre, 400, 300);
    const top = quad("top", centre, 100, 100);
    const l = layout([bottom, top]);
    expect(hitLayer(l, centre, [])?.clip).toBe("top");
    expect(hitLayer(l, centre, ["bottom"])?.clip).toBe("bottom");
    expect(hitLayer(l, { x: centre.x + 150, y: centre.y }, ["top"])?.clip).toBe("bottom");
    expect(hitLayer(l, { x: 0, y: 0 }, [])).toBeNull();
  });

  it("finds the rotation handle and the nearest corner within 8 CSS px", () => {
    const layer = quad("a", centre, 200, 100);
    const rotate = { x: centre.x, y: centre.y - 50 - 24 };
    const l = layout([layer], { clip: "a", rotate });
    expect(hitHandle(l, { x: rotate.x + 7, y: rotate.y }, 1)?.kind).toBe("rotate");
    expect(hitHandle(l, { x: rotate.x + 9, y: rotate.y }, 1)).toBeNull();
    // 8 CSS px are 16 window px at DPR 2.
    expect(hitHandle(l, { x: rotate.x + 15, y: rotate.y }, 2)?.kind).toBe("rotate");
    const corner = hitHandle(l, { x: centre.x + 103, y: centre.y + 52 }, 1);
    expect(corner).toMatchObject({ kind: "corner", index: 2 });
    expect(hitHandle(layout([layer]), layer.corners[0], 1)).toBeNull();
    expect(
      hitHandle(layout([{ ...layer, locked: true }], { clip: "a", rotate }), layer.corners[0], 1),
    ).toBeNull();
  });

  it("picks the resize cursor by the corner's on-screen diagonal", () => {
    const layer = quad("a", centre, 200, 100);
    expect(cornerCursor(layer, 0)).toBe("nwse-resize");
    expect(cornerCursor(layer, 1)).toBe("nesw-resize");
    expect(cornerCursor(layer, 2)).toBe("nwse-resize");
    // Rotated 90° clockwise, the source's top left is on screen at the top right.
    expect(cornerCursor(quad("a", centre, 200, 100, { rotation: 90 }), 0)).toBe("nesw-resize");
  });
});

describe("move", () => {
  it("adds the travel in canvas widths and heights", () => {
    const p = movedPosition({ x: 0.1, y: -0.2 }, { x: 96, y: -54 }, canvasRect);
    expect(p.x).toBeCloseTo(0.2);
    expect(p.y).toBeCloseTo(-0.3);
  });

  it("keeps only the larger axis with Shift", () => {
    expect(lockAxis({ x: 10, y: -4 })).toEqual({ x: 10, y: 0 });
    expect(lockAxis({ x: 3, y: -4 })).toEqual({ x: 0, y: -4 });
  });
});

describe("scale", () => {
  const layer = quad("a", centre, 200, 100);
  const p0 = layer.corners[2];

  it("scales uniformly by the distance ratio from the pivot", () => {
    const far = { x: centre.x + 200, y: centre.y + 100 };
    expect(uniformScale({ x: 1, y: 0.5 }, centre, p0, far)).toEqual({ x: 2, y: 1 });
    // Mirrored scale keeps its sign.
    expect(uniformScale({ x: -1, y: 1 }, centre, p0, far)).toEqual({ x: -2, y: 2 });
  });

  it("clamps the factor so both axes stay in range", () => {
    const huge = uniformScale({ x: 50, y: 10 }, centre, p0, { x: centre.x + 1000, y: centre.y + 500 });
    expect(huge.x).toBeCloseTo(CLIP_SCALE_MAX);
    expect(huge.y).toBeCloseTo(20);
    const tiny = uniformScale({ x: 1, y: 0.02 }, centre, p0, centre);
    expect(tiny.y).toBeCloseTo(CLIP_SCALE_MIN);
    expect(tiny.x).toBeCloseTo(0.5);
  });

  it("scales each axis on its own with Shift, along the layer's axes", () => {
    const wider = freeScale({ x: 1, y: 1 }, layer, p0, { x: p0.x + 100, y: p0.y });
    expect(wider.x).toBeCloseTo(2);
    expect(wider.y).toBeCloseTo(1);
    // Rotated 90°: the layer's x axis points down on screen.
    const turned = quad("a", centre, 200, 100, { rotation: 90 });
    const c = turned.corners[2];
    const taller = freeScale({ x: 1, y: 1 }, turned, c, { x: c.x, y: c.y + 100 });
    expect(taller.x).toBeCloseTo(2);
    expect(taller.y).toBeCloseTo(1);
  });

  it("gives a flipped layer the same factors as an unflipped one", () => {
    const flipped = quad("a", centre, 200, 100, { flipX: true, rotation: 30 });
    const plain = quad("a", centre, 200, 100, { rotation: 30 });
    const move = (l: ScreenLayer) => {
      const c = l.corners[2];
      return freeScale({ x: 1, y: 1 }, l, c, { x: c.x + 30, y: c.y + 10 });
    };
    const a = move(flipped);
    const fromSameScreenPoint = freeScale({ x: 1, y: 1 }, plain, flipped.corners[2], {
      x: flipped.corners[2].x + 30,
      y: flipped.corners[2].y + 10,
    });
    expect(a.x).toBeCloseTo(fromSameScreenPoint.x);
    expect(a.y).toBeCloseTo(fromSameScreenPoint.y);
    expect(move(plain).x).toBeGreaterThan(1);
  });

  it("stops at the minimum through the pivot and at the maximum", () => {
    const through = freeScale({ x: -1, y: 1 }, layer, p0, { x: centre.x - 50, y: p0.y });
    expect(through).toEqual({ x: -CLIP_SCALE_MIN, y: 1 });
    expect(freeScale({ x: 60, y: 1 }, layer, p0, { x: centre.x + 1000, y: p0.y }).x).toBe(CLIP_SCALE_MAX);
  });
});

describe("rotate", () => {
  it("measures clockwise degrees on screen", () => {
    expect(angleAround(centre, { x: centre.x + 10, y: centre.y })).toBe(0);
    expect(angleAround(centre, { x: centre.x, y: centre.y + 10 })).toBeCloseTo(90);
  });

  it("unwraps past ±180° so a drag can turn several times", () => {
    let turned = 0;
    for (const raw of [90, 170, -170, -90, 0, 90, -170]) turned = unwrapAngle(turned, raw);
    expect(turned).toBe(550);
    expect(unwrapAngle(0, -350)).toBe(10);
  });

  it("rounds the result to 15° steps with Shift", () => {
    expect(rotatedValue(10, 12, false)).toBe(22);
    expect(rotatedValue(10, 12, true)).toBe(15);
    expect(rotatedValue(10, -12, true)).toBe(0);
    expect(Object.is(rotatedValue(-3, 0, true), 0)).toBe(true);
  });
});

describe("snapping", () => {
  const dragged = quad("a", { x: 200, y: 200 }, 100, 60);
  const other = quad("b", { x: 700, y: 400 }, 200, 100);
  const l = layout([dragged, other]);
  const box = boundsOf(dragged.corners);
  const targets = snapTargets(l, "a");
  const both = { x: true, y: true };

  it("snaps the centre to the canvas centre within the distance, with guides in canvas pixels", () => {
    // The canvas centre is (500, 280): 297 px right, 77 px down is 3 px off on each axis.
    const result = snapMove(box, { x: 297, y: 77 }, targets, 6, both, canvasRect, canvasSize);
    expect(result.delta).toEqual({ x: 300, y: 80 });
    expect(result.guides).toEqual([
      { axis: "vertical", x: 960 },
      { axis: "horizontal", y: 540 },
    ]);
  });

  it("does not snap beyond the distance", () => {
    const result = snapMove(box, { x: 290, y: 70 }, targets, 6, both, canvasRect, canvasSize);
    expect(result.delta).toEqual({ x: 290, y: 70 });
    expect(result.guides).toEqual([]);
  });

  it("snaps an edge to another layer's edge, the closest pair winning", () => {
    // Dragged right edge at 250 + dx; the other layer's left edge is at 600.
    const result = snapMove(box, { x: 348, y: 0 }, targets, 6, both, canvasRect, canvasSize);
    expect(result.delta.x).toBe(350);
    expect(result.guides).toContainEqual({ axis: "vertical", x: (600 - 20) * 2 });
  });

  it("snaps only the free axis", () => {
    const result = snapMove(box, { x: 297, y: 0 }, targets, 6, { x: true, y: false }, canvasRect, canvasSize);
    expect(result.delta).toEqual({ x: 300, y: 0 });
    expect(result.guides.every((g) => g.axis === "vertical")).toBe(true);
  });

  it("targets the canvas edges and the other layers, not the dragged one", () => {
    expect(targets.xs).toEqual([20, 500, 980, 600, 700, 800]);
    expect(targets.ys).toEqual([10, 280, 550, 350, 400, 450]);
  });
});
