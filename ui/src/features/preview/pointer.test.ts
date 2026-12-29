import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type ClipId, mockCommands, type PreviewGuide_Deserialize, type RegionBox } from "@/bindings";
import { clip, projectState, S, track, visual } from "@/features/inspector/testProject";
import { setPlayhead } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";

import type { Point, ScreenLayer, ScreenLayout } from "./manipulate";
import { appPointerDeps, attachPreviewPointer, type PreviewPointerDeps } from "./pointer";
import type { Pan } from "./previewView";

/** An upright layer centred on `pivot`, `w` x `h` window pixels. */
const rect = (clip: ClipId, pivot: Point, w: number, h: number, locked = false): ScreenLayer => ({
  clip,
  corners: [
    { x: pivot.x - w / 2, y: pivot.y - h / 2 },
    { x: pivot.x + w / 2, y: pivot.y - h / 2 },
    { x: pivot.x + w / 2, y: pivot.y + h / 2 },
    { x: pivot.x - w / 2, y: pivot.y + h / 2 },
  ],
  pivot,
  locked,
});

// A 1000 x 500 canvas drawn 1:1 at the origin; the area's top left is at client (0, 0).
const canvasRect = { x: 0, y: 0, width: 1000, height: 500 };
const bg = rect("bg", { x: 500, y: 250 }, 1000, 500);
const logo = rect("logo", { x: 200, y: 100 }, 100, 50);
const lockedLayer = rect("locked", { x: 800, y: 400 }, 100, 50, true);

let frames: FrameRequestCallback[];
const nextFrame = () => {
  const due = frames;
  frames = [];
  for (const callback of due) callback(0);
};

let log: string[];
let guides: (readonly PreviewGuide_Deserialize[])[];
let layout: ScreenLayout;
let selection: ClipId[];
let playing: boolean;
let zoomed: boolean;
let captureCalls: number;
let element: HTMLDivElement;
let detach: () => void;

const deps: PreviewPointerDeps = {
  layout: () => layout,
  dpr: () => 1,
  playing: () => playing,
  pause: () => log.push("pause"),
  zoomed: () => zoomed,
  zoom: (direction) => log.push(`zoom ${direction}`),
  pan: (): Pan => ({ x: 0.1, y: 0 }),
  dragPan: (start, dx, dy) => log.push(`pan ${start.x} ${dx} ${dy}`),
  selection: () => selection,
  select: (clip) => {
    selection = [clip, `${clip}-audio`];
    log.push(`select ${clip}`);
  },
  clear: () => {
    selection = [];
    log.push("clear");
  },
  values: (clip) =>
    clip === "logo" ? { position: { x: -0.3, y: -0.3 }, scale: { x: 1, y: 1 }, rotation: 10 } : null,
  canvasSize: () => ({ width: 2000, height: 1000 }),
  setGuides: (next) => guides.push(next),
  editText: (clip) => log.push(`edit ${clip}`),
  send: (clip, value, phase) => {
    // Rounded, so float noise (-0.24999999999999997) does not matter.
    const text = JSON.stringify(value.value, (_, v: unknown) =>
      typeof v === "number" ? Math.round(v * 1e4) / 1e4 : v,
    );
    log.push(`${phase} ${clip} ${value.property} ${text}`);
    return Promise.resolve(null);
  },
  sendEffect: (ref, param, value, phase) => {
    const text = JSON.stringify(value, (_, v: unknown) =>
      typeof v === "number" ? Math.round(v * 1e4) / 1e4 : v,
    );
    log.push(`${phase} ${ref.clip}/${ref.effect} ${param} ${text}`);
    return Promise.resolve(null);
  },
};

const pointer = (type: string, x: number, y: number, init: PointerEventInit = {}) => {
  const event = new PointerEvent(type, {
    pointerId: 1,
    clientX: x,
    clientY: y,
    button: 0,
    cancelable: true,
    ...init,
  });
  element.dispatchEvent(event);
  return event;
};

/** Press at `from`, drag to `to` (past the threshold), one animation frame. */
const drag = (from: Point, to: Point, init: PointerEventInit = {}) => {
  pointer("pointerdown", from.x, from.y, init);
  pointer("pointermove", to.x, to.y, init);
  nextFrame();
};

beforeEach(() => {
  log = [];
  guides = [];
  frames = [];
  layout = { canvasRect, layers: [bg, logo, lockedLayer], handles: null, mask: null };
  selection = [];
  playing = false;
  zoomed = false;
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => frames.push(callback));
  vi.stubGlobal("cancelAnimationFrame", () => undefined);
  mockCommands({
    cancelGesture: () => {
      log.push("cancel");
      return null;
    },
  });
  element = document.createElement("div");
  let captured = false;
  captureCalls = 0;
  element.setPointerCapture = () => {
    captureCalls += 1;
    captured = true;
  };
  element.releasePointerCapture = () => (captured = false);
  element.hasPointerCapture = () => captured;
  detach = attachPreviewPointer(element, deps);
});

afterEach(() => {
  detach();
  vi.unstubAllGlobals();
});

describe("preview pointer: double-click (F2.02)", () => {
  const dblclick = (x: number, y: number) =>
    element.dispatchEvent(new MouseEvent("dblclick", { clientX: x, clientY: y, button: 0 }));

  it("asks to edit the layer under the pointer, never while playing", () => {
    dblclick(210, 110);
    playing = true;
    dblclick(210, 110);
    expect(log).toEqual(["edit logo"]);
  });

  it("does nothing off every layer", () => {
    layout = { canvasRect, layers: [logo], handles: null, mask: null };
    dblclick(900, 50);
    expect(log).toEqual([]);
  });
});

describe("preview pointer: selection", () => {
  it("selects the top-most layer on press, without a gesture", () => {
    pointer("pointerdown", 210, 110);
    pointer("pointerup", 210, 110);
    expect(log).toEqual(["select logo"]);
    expect(selection).toEqual(["logo", "logo-audio"]);
  });

  it("acts on the selected layer even under another one", () => {
    selection = ["bg"];
    pointer("pointerdown", 210, 110);
    pointer("pointerup", 210, 110);
    expect(log).toEqual([]);
  });

  it("clears the selection on a press on no layer and does not pan at fit", () => {
    layout = { canvasRect, layers: [logo], handles: null, mask: null };
    selection = ["logo"];
    pointer("pointerdown", 600, 300);
    pointer("pointermove", 650, 300);
    pointer("pointerup", 650, 300);
    expect(log).toEqual(["clear"]);
  });

  it("only pauses on a press while playing", () => {
    playing = true;
    pointer("pointerdown", 210, 110);
    pointer("pointermove", 260, 110);
    nextFrame();
    pointer("pointerup", 260, 110);
    expect(log).toEqual(["pause"]);
  });
});

describe("preview pointer: gestures", () => {
  it("never takes DOM pointer capture for untrusted (native input adapter) events", async () => {
    selection = ["logo"];
    drag({ x: 200, y: 100 }, { x: 250, y: 140 });
    pointer("pointerup", 250, 140);
    await vi.waitFor(() => expect(log.at(-1)).toMatch(/^commit logo position/));
    zoomed = true;
    drag({ x: 950, y: 50 }, { x: 900, y: 60 }, { button: 1, buttons: 4 });
    pointer("pointerup", 900, 60, { button: 1 });
    expect(captureCalls).toBe(0);
  });

  it("moves a layer as one gesture: an update per frame, one commit, guides cleared", async () => {
    selection = ["logo"];
    pointer("pointerdown", 200, 100);
    pointer("pointermove", 202, 100); // within the threshold: no gesture
    nextFrame();
    expect(log).toEqual([]);
    pointer("pointermove", 230, 100, { altKey: true });
    pointer("pointermove", 250, 140, { altKey: true });
    nextFrame();
    await vi.waitFor(() => expect(log).toEqual(['update logo position {"x":-0.25,"y":-0.22}']));
    pointer("pointerup", 300, 150, { altKey: true });
    await vi.waitFor(() => expect(log).toHaveLength(2));
    expect(log[1]).toBe('commit logo position {"x":-0.2,"y":-0.2}');
    expect(guides.at(-1)).toEqual([]);
  });

  it("snaps a move to the canvas centre and sends the guides; Alt turns snapping off", async () => {
    selection = ["logo"];
    // The logo's centre (200, 100) dragged by (297, 148) is 3 px from the canvas centre (500, 250).
    drag({ x: 200, y: 100 }, { x: 497, y: 248 });
    await vi.waitFor(() => expect(log).toEqual(['update logo position {"x":0,"y":0}']));
    expect(guides.at(-1)).toEqual([
      { axis: "vertical", x: 1000 },
      { axis: "horizontal", y: 500 },
    ]);
    pointer("pointermove", 497, 248, { altKey: true });
    nextFrame();
    await vi.waitFor(() => expect(log).toHaveLength(2));
    expect(log[1]).toBe('update logo position {"x":-0.003,"y":-0.004}');
    expect(guides.at(-1)).toEqual([]);
  });

  it("keeps a move on one axis with Shift", async () => {
    selection = ["logo"];
    drag({ x: 200, y: 100 }, { x: 300, y: 120 }, { shiftKey: true, altKey: true });
    await vi.waitFor(() => expect(log).toEqual(['update logo position {"x":-0.2,"y":-0.3}']));
  });

  it("scales from a corner handle about the pivot", async () => {
    selection = ["logo"];
    layout = { ...layout, handles: { clip: "logo", rotate: { x: 200, y: 51 } } };
    // Bottom right corner (250, 125) dragged to twice its distance from the pivot.
    drag({ x: 250, y: 125 }, { x: 300, y: 150 });
    await vi.waitFor(() => expect(log).toEqual(['update logo scale {"x":2,"y":2}']));
    pointer("pointerup", 300, 150, { shiftKey: true });
    await vi.waitFor(() => expect(log).toHaveLength(2));
    // Shift: each axis on its own (x: 100 / 50, y: 50 / 25).
    expect(log[1]).toBe('commit logo scale {"x":2,"y":2}');
  });

  it("rotates from the rotation handle, in 15° steps with Shift", async () => {
    selection = ["logo"];
    layout = { ...layout, handles: { clip: "logo", rotate: { x: 200, y: 51 } } };
    // From straight above the pivot to straight right of it: a quarter turn clockwise.
    drag({ x: 200, y: 51 }, { x: 260, y: 100 });
    await vi.waitFor(() => expect(log).toEqual(["update logo rotation 100"]));
    pointer("pointermove", 260, 95, { shiftKey: true });
    nextFrame();
    await vi.waitFor(() => expect(log).toHaveLength(2));
    expect(log[1]).toBe("update logo rotation 90");
  });

  it("cancels on Escape, which does nothing else, and ignores the rest of the drag", async () => {
    selection = ["logo"];
    drag({ x: 200, y: 100 }, { x: 240, y: 100 });
    await vi.waitFor(() => expect(log).toHaveLength(1));
    const escape = new KeyboardEvent("keydown", { key: "Escape", cancelable: true });
    window.dispatchEvent(escape);
    expect(escape.defaultPrevented).toBe(true);
    pointer("pointermove", 260, 100);
    pointer("pointerup", 260, 100);
    nextFrame();
    await vi.waitFor(() => expect(log.at(-1)).toBe("cancel"));
    expect(log).toHaveLength(2);
    expect(guides.at(-1)).toEqual([]);
  });

  it("cancels when the pointer capture is lost", async () => {
    selection = ["logo"];
    drag({ x: 200, y: 100 }, { x: 240, y: 100 });
    await vi.waitFor(() => expect(log).toHaveLength(1));
    pointer("lostpointercapture", 240, 100);
    await vi.waitFor(() => expect(log.at(-1)).toBe("cancel"));
  });

  it("selects a locked layer but refuses to drag it", () => {
    pointer("pointerdown", 800, 400);
    pointer("pointermove", 850, 400);
    nextFrame();
    expect(element.style.cursor).toBe("not-allowed");
    pointer("pointerup", 850, 400);
    expect(log).toEqual(["select locked"]);
  });
});

describe("preview pointer: zoom and pan", () => {
  it("pans a zoomed preview from a press on no layer, and moves a layer instead of panning", async () => {
    zoomed = true;
    layout = { canvasRect, layers: [logo], handles: null, mask: null };
    pointer("pointerdown", 600, 300);
    pointer("pointermove", 620, 310);
    pointer("pointerup", 620, 310);
    expect(log).toEqual(["clear", "pan 0.1 20 10"]);

    log = [];
    drag({ x: 200, y: 100 }, { x: 260, y: 100 }, { altKey: true });
    await vi.waitFor(() => expect(log).toEqual(["select logo", 'update logo position {"x":-0.24,"y":-0.3}']));
  });

  it("pans with the middle button over a layer when zoomed, never at fit", () => {
    const down = pointer("pointerdown", 200, 100, { button: 1 });
    expect(down.defaultPrevented).toBe(true);
    pointer("pointermove", 230, 100);
    pointer("pointerup", 230, 100, { button: 1 });
    expect(log).toEqual([]);

    zoomed = true;
    pointer("pointerdown", 200, 100, { button: 1 });
    pointer("pointermove", 230, 100);
    pointer("pointerup", 230, 100, { button: 1 });
    expect(log).toEqual(["pan 0.1 30 0"]);
  });

  it("zooms with Ctrl+wheel, except during a manipulation", () => {
    const wheel = () =>
      element.dispatchEvent(new WheelEvent("wheel", { deltaY: -100, ctrlKey: true, cancelable: true }));
    expect(wheel()).toBe(false);
    expect(log).toEqual(["zoom 1"]);
    selection = ["logo"];
    drag({ x: 200, y: 100 }, { x: 240, y: 100 }, { altKey: true });
    log = [];
    expect(wheel()).toBe(false);
    expect(log).toEqual([]);
  });
});

describe("preview pointer: cursors", () => {
  it("shows move over a layer, resize on corners and rotate on the rotation handle", () => {
    selection = ["logo"];
    layout = { ...layout, handles: { clip: "logo", rotate: { x: 200, y: 51 } } };
    const at = (x: number, y: number) => {
      pointer("pointermove", x, y);
      return element.style.cursor;
    };
    expect(at(220, 110)).toBe("move");
    expect(at(150, 75)).toBe("nwse-resize");
    expect(at(250, 75)).toBe("nesw-resize");
    expect(at(200, 51)).toContain("grab");
    expect(at(800, 400)).toBe("");
    zoomed = true;
    layout = { canvasRect, layers: [], handles: null, mask: null };
    expect(at(10, 10)).toBe("grab");
  });
});

describe("preview pointer: mask handles (task 0560)", () => {
  // The logo's source (2:1) is drawn upright over 100 x 50 px at (150, 75): one source height is
  // 50 px. A circle mask at the centre, 0.4 x 0.6 source heights, not rotated.
  const mask = {
    clip: "logo",
    instance: "m1",
    origin: { x: 150, y: 75 },
    u: { x: 100, y: 0 },
    v: { x: 0, y: 50 },
    aspect: 2,
    center: { x: 200, y: 100 },
    width: { x: 210, y: 100 },
    height: { x: 200, y: 115 },
    rotate: { x: 200, y: 50 },
  };

  beforeEach(() => {
    selection = ["logo"];
    layout = { canvasRect, layers: [bg, logo], handles: { clip: "logo", rotate: { x: 200, y: 51 } }, mask };
  });

  it("moves the centre in source UV", async () => {
    drag({ x: 200, y: 100 }, { x: 225, y: 110 });
    await vi.waitFor(() => expect(log).toEqual(['update logo/m1 center {"x":0.75,"y":0.7}']));
  });

  it("sizes along the mask's own axes, in source heights", async () => {
    drag({ x: 210, y: 100 }, { x: 230, y: 100 });
    pointer("pointerup", 230, 100);
    await vi.waitFor(() => expect(log).toHaveLength(2));
    drag({ x: 200, y: 115 }, { x: 200, y: 130 });
    await vi.waitFor(() => expect(log).toHaveLength(3));
    expect(log).toEqual([
      "update logo/m1 width 1.2",
      "commit logo/m1 width 1.2",
      "update logo/m1 height 1.2",
    ]);
  });

  it("rotates around the centre; the mask wins over the clip's rotation handle", async () => {
    drag({ x: 200, y: 50 }, { x: 250, y: 100 });
    pointer("pointerup", 250, 100);
    await vi.waitFor(() => expect(log).toEqual(["update logo/m1 rotation 90", "commit logo/m1 rotation 90"]));
  });
});

describe("preview pointer: chroma key picker (task 0560)", () => {
  it("picks on the armed clip's picture at the canvas pixel, then disarms", () => {
    let armed: ClipId[] | null = ["logo"];
    detach();
    detach = attachPreviewPointer(element, {
      ...deps,
      eyedropper: () => armed,
      disarm: () => (armed = null),
      pick: (clips, clip, point) => log.push(`pick ${clips.join()} ${clip} ${point.x} ${point.y}`),
    });
    layout = { canvasRect, layers: [bg, logo], handles: null, mask: null };
    pointer("pointerdown", 200, 100);
    pointer("pointerdown", 200, 100);
    // 1000 x 500 on screen, a 2000 x 1000 canvas.
    expect(log).toEqual(["pick logo logo 400 200", "select logo"]);
  });
});

describe("preview pointer: track object draw mode (task 0766)", () => {
  let armed: { clip: ClipId; aspect: number } | null;
  let drafts: (RegionBox | null)[];
  // The logo's source spans 150..250 x 75..125 on screen: one source width is 100 px.
  const region = { clip: "logo", origin: { x: 150, y: 75 }, u: { x: 100, y: 0 }, v: { x: 0, y: 50 } };

  beforeEach(() => {
    armed = { clip: "logo", aspect: 2 };
    drafts = [];
    detach();
    detach = attachPreviewPointer(element, {
      ...deps,
      regionDraw: () => armed,
      setDraft: (box) => drafts.push(box),
      track: (clip, box) => {
        const round = (n: number | null) => Math.round((n ?? 0) * 1e4) / 1e4;
        log.push(
          `track ${clip} ${[box.center.x, box.center.y, box.size.x, box.size.y].map(round).join(" ")}`,
        );
        armed = null;
      },
      disarmRegion: () => {
        log.push("disarm");
        armed = null;
      },
    });
    layout = { canvasRect, layers: [bg, logo], handles: null, mask: null, region };
  });

  it("draws the box while dragging and starts tracking on release, without selecting", () => {
    pointer("pointerdown", 160, 80);
    pointer("pointermove", 200, 100);
    pointer("pointermove", 210, 105);
    pointer("pointerup", 210, 105);
    expect(drafts).toHaveLength(2);
    expect(drafts[1]?.center.x).toBeCloseTo(0.35);
    expect(drafts[1]?.size.y).toBeCloseTo(0.5);
    expect(log).toEqual(["track logo 0.35 0.35 0.5 0.5"]);
    expect(selection).toEqual([]);
    expect(element.style.cursor).toBe("");
  });

  it("keeps the mode armed after a box too small or a plain click", () => {
    pointer("pointerdown", 160, 80);
    pointer("pointerup", 160, 80);
    expect(drafts).toEqual([]);
    pointer("pointerdown", 160, 80);
    pointer("pointermove", 160.5, 90);
    pointer("pointerup", 160.5, 90);
    // Half a pixel of a 100 px source is 0.5 %: the draft goes away, nothing starts.
    expect(drafts.at(-1)).toBeNull();
    expect(log).toEqual([]);
    expect(armed).not.toBeNull();
    pointer("pointermove", 170, 90);
    expect(element.style.cursor).toBe("crosshair");
  });

  it("ignores a press while the engine has not published the armed clip's mapping", () => {
    layout = { ...layout, region: null };
    pointer("pointerdown", 160, 80);
    pointer("pointermove", 200, 100);
    pointer("pointerup", 200, 100);
    expect(drafts).toEqual([]);
    expect(log).toEqual([]);
  });

  it("Escape leaves the mode, also in the middle of a drag", () => {
    pointer("pointerdown", 160, 80);
    pointer("pointermove", 200, 100);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", cancelable: true }));
    pointer("pointerup", 200, 100);
    expect(log).toEqual(["disarm"]);
    armed = { clip: "logo", aspect: 2 };
    const escape = new KeyboardEvent("keydown", { key: "Escape", cancelable: true });
    window.dispatchEvent(escape);
    expect(escape.defaultPrevented).toBe(true);
    expect(log).toEqual(["disarm", "disarm"]);
  });

  it("only pauses when pressed while playing", () => {
    playing = true;
    pointer("pointerdown", 160, 80);
    pointer("pointermove", 200, 100);
    pointer("pointerup", 200, 100);
    expect(log).toEqual(["pause"]);
    expect(drafts).toEqual([]);
  });
});

describe("preview pointer: cutout brush (task 0930)", () => {
  let brush: { clip: ClipId; at: number } | null;
  let strokes: number[];
  const region = { clip: "logo", origin: { x: 150, y: 75 }, u: { x: 100, y: 0 }, v: { x: 0, y: 50 } };

  beforeEach(() => {
    brush = { clip: "logo", at: S };
    strokes = [];
    detach();
    detach = attachPreviewPointer(element, {
      ...deps,
      brush: () => brush,
      setStroke: (stroke) => strokes.push(stroke.length),
      paint: (clip, at, stroke) =>
        log.push(
          `paint ${clip} ${at / S} ${stroke.map((p) => `${p.x.toFixed(2)},${p.y.toFixed(2)}`).join(" ")}`,
        ),
      disarmBrush: () => {
        log.push("disarm");
        brush = null;
      },
    });
    layout = { canvasRect, layers: [bg, logo], handles: null, mask: null, region };
  });

  it("paints a stroke in the source picture and stays on, without selecting or moving the clip", () => {
    pointer("pointermove", 170, 90);
    expect(element.style.cursor).toBe("crosshair");
    pointer("pointerdown", 160, 100);
    pointer("pointermove", 161, 100);
    pointer("pointermove", 180, 100);
    pointer("pointermove", 200, 100);
    pointer("pointerup", 200, 100);
    expect(strokes).toEqual([1, 2, 3, 0]);
    pointer("pointerdown", 220, 90);
    pointer("pointerup", 220, 90);
    expect(log).toEqual(["paint logo 1 0.10,0.50 0.30,0.50 0.50,0.50", "paint logo 1 0.70,0.30"]);
    expect(selection).toEqual([]);
  });

  it("ignores a press while the engine has not published the clip's mapping", () => {
    layout = { ...layout, region: null };
    pointer("pointerdown", 160, 100);
    pointer("pointermove", 200, 100);
    pointer("pointerup", 200, 100);
    expect(log).toEqual([]);
    expect(strokes).toEqual([]);
  });

  it("drops the stroke when the brush goes to another clip or away in the middle of it", () => {
    pointer("pointerdown", 160, 100);
    brush = { clip: "bg", at: S };
    pointer("pointermove", 200, 100);
    pointer("pointerup", 200, 100);
    brush = { clip: "logo", at: S };
    pointer("pointerdown", 160, 100);
    brush = null;
    pointer("pointerup", 160, 100);
    expect(log).toEqual([]);
  });

  it("paints on the frame that was pressed, also when the playhead moves meanwhile", () => {
    pointer("pointerdown", 160, 100);
    brush = { clip: "logo", at: 2 * S };
    pointer("pointerup", 160, 100);
    expect(log).toEqual(["paint logo 1 0.10,0.50"]);
  });

  it("Escape puts the brush away, also in the middle of a stroke", () => {
    pointer("pointerdown", 160, 100);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", cancelable: true }));
    pointer("pointermove", 200, 100);
    pointer("pointerup", 200, 100);
    expect(log).toEqual(["disarm"]);
    brush = { clip: "logo", at: S };
    const escape = new KeyboardEvent("keydown", { key: "Escape", cancelable: true });
    window.dispatchEvent(escape);
    expect(escape.defaultPrevented).toBe(true);
    expect(log).toEqual(["disarm", "disarm"]);
  });

  it("drops the stroke on a lost capture and on window blur", () => {
    pointer("pointerdown", 160, 100);
    pointer("pointercancel", 160, 100);
    pointer("pointerdown", 160, 100);
    window.dispatchEvent(new Event("blur"));
    pointer("pointerup", 160, 100);
    expect(strokes).toEqual([1, 0, 1, 0]);
    expect(log).toEqual([]);
  });

  it("only pauses when pressed while playing", () => {
    playing = true;
    pointer("pointerdown", 160, 100);
    pointer("pointerup", 160, 100);
    expect(log).toEqual(["pause"]);
  });
});

describe("preview pointer: keyframed transform (app deps)", () => {
  let calls: [string, unknown][];

  /** "logo" with keyframed position (static value off screen), "still" without keyframes. */
  const project = () =>
    projectState([
      track("main", "video", [
        clip("logo", {
          visual: visual({
            position: {
              value: { x: -0.9, y: -0.9 },
              keyframes: [
                { time: 0, value: { x: 0, y: 0 }, easing: "linear" },
                { time: S, value: { x: 0.2, y: 0.4 }, easing: "linear" },
              ],
            },
          }),
        }),
        clip("still", { visual: visual({ position: { value: { x: -0.3, y: -0.3 } } }) }),
      ]),
    ]);

  beforeEach(() => {
    calls = [];
    useProjectStore.setState({ state: project() });
    setPlayhead(S / 2);
    mockCommands({
      cancelGesture: () => null,
      evaluateClip: (args) => {
        calls.push(["evaluateClip", args]);
        return {
          visual: {
            position: { x: 0.1, y: 0.2 },
            scale: { x: 1, y: 1 },
            rotation: 0,
            opacity: 1,
            crop: { left: 0, top: 0, right: 0, bottom: 0 },
          },
          volume: null,
          effects: [],
        };
      },
      setClipProperty: (args) => (calls.push(["setClipProperty", args]), null),
    });
    detach();
    const { prepare, values, send } = appPointerDeps;
    detach = attachPreviewPointer(element, { ...deps, prepare, values, send });
  });

  afterEach(() => {
    useProjectStore.setState({ state: null });
    setPlayhead(0);
  });

  const sent = () => calls.filter(([name]) => name === "setClipProperty").map(([, args]) => args);

  it("starts from the evaluated values and writes the keyframe at the playhead", async () => {
    selection = ["logo"];
    pointer("pointerdown", 200, 100);
    expect(calls).toEqual([["evaluateClip", { clip: "logo", at: S / 2 }]]);
    // Past the threshold before the evaluation is back: still pressed, nothing sent.
    pointer("pointermove", 300, 100, { altKey: true });
    nextFrame();
    expect(sent()).toEqual([]);
    await vi.waitFor(() => {
      pointer("pointermove", 300, 100, { altKey: true });
      nextFrame();
      expect(sent()).toHaveLength(1);
    });
    // 100 px on a 1000 px canvas from the evaluated (0.1, 0.2), never the static (-0.9, -0.9).
    const [update] = sent() as { value: { value: { x: number; y: number } }; at: unknown }[];
    expect(update?.at).toBe(S / 2);
    expect(update?.value.value.x).toBeCloseTo(0.2);
    expect(update?.value.value.y).toBeCloseTo(0.2);
    pointer("pointerup", 300, 100, { altKey: true });
    await vi.waitFor(() => expect(sent()).toHaveLength(2));
    expect(sent()[1]).toMatchObject({ phase: "commit", at: S / 2 });
  });

  it("sends a static property with `at: null`, without evaluating", async () => {
    selection = ["still"];
    layout = { canvasRect, layers: [rect("still", { x: 350, y: 175 }, 100, 50)], handles: null, mask: null };
    drag({ x: 350, y: 175 }, { x: 450, y: 175 }, { altKey: true });
    await vi.waitFor(() => expect(sent()).toHaveLength(1));
    expect(calls.some(([name]) => name === "evaluateClip")).toBe(false);
    expect(sent()[0]).toMatchObject({ clips: ["still"], at: null, phase: "update" });
    // 100 px on a 1000 px canvas from the static (-0.3, -0.3).
    const [update] = sent() as { value: { property: string; value: { x: number; y: number } } }[];
    expect(update?.value.property).toBe("position");
    expect(update?.value.value.x).toBeCloseTo(-0.2);
    expect(update?.value.value.y).toBeCloseTo(-0.3);
  });
});

describe("preview pointer: choosing faces (task 0775)", () => {
  const face = (region: string, pivot: Point, size: number) => ({
    region,
    corners: rect("", pivot, size, size).corners,
  });

  beforeEach(() => {
    detach();
    detach = attachPreviewPointer(element, {
      ...deps,
      toggleFace: (region) => log.push(`toggle ${region}`),
    });
    layout = {
      canvasRect,
      layers: [bg],
      handles: null,
      mask: null,
      faces: [face("wide", { x: 500, y: 250 }, 200), face("small", { x: 540, y: 250 }, 40)],
    };
  });

  it("toggles the smallest face under a click and moves nothing", () => {
    drag({ x: 540, y: 250 }, { x: 600, y: 300 });
    pointer("pointerup", 600, 300);
    pointer("pointerdown", 420, 250);
    pointer("pointerup", 420, 250);
    expect(log).toEqual(["toggle small", "toggle wide"]);
    pointer("pointermove", 420, 250);
    expect(element.style.cursor).toBe("pointer");
  });

  it("leaves clicks beside the boxes, and all clicks while playing, to the clips", () => {
    pointer("pointerdown", 100, 100);
    pointer("pointerup", 100, 100);
    expect(log).toEqual(["select bg"]);
    playing = true;
    pointer("pointerdown", 540, 250);
    pointer("pointerup", 540, 250);
    expect(log).not.toContain("toggle small");
  });
});
