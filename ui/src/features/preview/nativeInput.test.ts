import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { events, mockCommands, type PreviewCursor, type PreviewPointer } from "@/bindings";

import { attachNativeInput, previewCursor } from "./nativeInput";

let picture: HTMLDivElement;
let slot: HTMLDivElement;
let cursors: PreviewCursor[];
let received: Event[];
let detach: () => void;

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

const input = (fields: Partial<PreviewPointer>): PreviewPointer => ({
  kind: "move",
  x: 0,
  y: 0,
  button: 0,
  buttons: 0,
  ctrl: false,
  shift: false,
  alt: false,
  meta: false,
  deltaY: 0,
  ...fields,
});

const send = async (fields: Partial<PreviewPointer>) => {
  await events.previewPointer.emit(input(fields));
  await settle();
};

beforeEach(async () => {
  cursors = [];
  received = [];
  mockCommands({ setPreviewCursor: ({ cursor }) => void cursors.push(cursor) });
  picture = document.createElement("div");
  slot = document.createElement("div");
  picture.append(slot);
  document.body.append(picture);
  slot.getBoundingClientRect = () => new DOMRect(100.4, 50.2, 640, 360);
  for (const type of ["pointerdown", "pointermove", "pointerup", "pointercancel", "wheel", "dblclick"]) {
    picture.addEventListener(type, (event) => received.push(event));
  }
  vi.stubGlobal("devicePixelRatio", 1);
  detach = attachNativeInput(slot, picture);
  await settle();
});

afterEach(() => {
  detach();
  picture.remove();
  vi.unstubAllGlobals();
});

describe("native preview input: pointer events", () => {
  it("converts preview-window pixels to client coordinates at dpr 1", async () => {
    await send({ kind: "move", x: 10, y: 20 });
    const event = received[0] as PointerEvent;
    // round(100.4) + 10, round(50.2) + 20
    expect([event.clientX, event.clientY]).toEqual([110, 70]);
  });

  it("converts preview-window pixels to client coordinates at dpr 1.25", async () => {
    vi.stubGlobal("devicePixelRatio", 1.25);
    await send({ kind: "move", x: 10, y: 20 });
    const event = received[0] as PointerEvent;
    // (round(125.5) + 10) / 1.25, (round(62.75) + 20) / 1.25
    expect(event.clientX).toBeCloseTo(108.8);
    expect(event.clientY).toBeCloseTo(66.4);
  });

  it("dispatches untrusted pointer events that bubble to the picture", async () => {
    await send({ kind: "down", button: 2, buttons: 2, ctrl: true, shift: true });
    await send({ kind: "move", buttons: 2, alt: true, meta: true });
    await send({ kind: "up", button: 2, buttons: 0 });
    await send({ kind: "cancel" });

    expect(received.map((e) => e.type)).toEqual(["pointerdown", "pointermove", "pointerup", "pointercancel"]);
    for (const event of received) {
      expect(event).toBeInstanceOf(PointerEvent);
      expect(event.target).toBe(slot);
      expect(event.isTrusted).toBe(false);
      expect(event.bubbles).toBe(true);
      expect(event.cancelable).toBe(true);
      const pointer = event as PointerEvent;
      expect(pointer.pointerId).toBe(1);
      expect(pointer.pointerType).toBe("mouse");
      expect(pointer.isPrimary).toBe(true);
    }
    const [down, move, up] = received as PointerEvent[];
    expect([down?.button, down?.buttons, down?.ctrlKey, down?.shiftKey, down?.altKey]).toEqual([
      2,
      2,
      true,
      true,
      false,
    ]);
    expect([move?.button, move?.buttons, move?.altKey, move?.metaKey]).toEqual([-1, 2, true, true]);
    expect([up?.button, up?.buttons]).toEqual([2, 0]);
  });

  it("dispatches a wheel event with the delta and modifiers", async () => {
    await send({ kind: "wheel", x: 5, y: 5, deltaY: -100, ctrl: true });
    const event = received[0] as WheelEvent;
    expect(event).toBeInstanceOf(WheelEvent);
    expect([event.deltaY, event.deltaMode, event.ctrlKey, event.cancelable]).toEqual([-100, 0, true, true]);
    expect([event.clientX, event.clientY]).toEqual([105, 55]);
  });

  it("dispatches a double-click", async () => {
    await send({ kind: "dblclick", x: 1, y: 2 });
    const event = received[0] as MouseEvent;
    expect(event.type).toBe("dblclick");
    expect([event.detail, event.button, event.bubbles]).toEqual([2, 0, true]);
  });

  it("blurs the focused element on down only", async () => {
    const field = document.createElement("input");
    document.body.append(field);
    field.focus();
    await send({ kind: "move" });
    expect(document.activeElement).toBe(field);
    await send({ kind: "down", buttons: 1 });
    expect(document.activeElement).not.toBe(field);
    field.remove();
  });
});

describe("native preview input: cursor", () => {
  it("maps CSS cursors", () => {
    expect(previewCursor("")).toBe("default");
    expect(previewCursor("pointer")).toBe("default");
    expect(previewCursor("move")).toBe("move");
    expect(previewCursor("crosshair")).toBe("crosshair");
    expect(previewCursor("grab")).toBe("grab");
    expect(previewCursor("grabbing")).toBe("grabbing");
    expect(previewCursor("ew-resize")).toBe("ewResize");
    expect(previewCursor("ns-resize")).toBe("nsResize");
    expect(previewCursor("nwse-resize")).toBe("nwseResize");
    expect(previewCursor("nesw-resize")).toBe("neswResize");
    expect(previewCursor("not-allowed")).toBe("notAllowed");
    expect(previewCursor('url("data:image/svg+xml,%3Csvg%3E") 12 12, crosshair')).toBe("rotate");
  });

  it("mirrors the picture's cursor, only on change", async () => {
    picture.style.cursor = "grab";
    await settle();
    picture.style.cursor = "grab";
    picture.style.width = "10px";
    await settle();
    picture.style.cursor = "not-allowed";
    await settle();
    picture.style.cursor = "";
    await settle();
    expect(cursors).toEqual(["grab", "notAllowed", "default"]);
  });

  it("detach stops listening and resets the cursor", async () => {
    picture.style.cursor = "crosshair";
    await settle();
    detach();
    await send({ kind: "move" });
    picture.style.cursor = "grab";
    await settle();
    expect(received).toEqual([]);
    expect(cursors).toEqual(["crosshair", "default"]);
    detach = () => undefined;
  });
});
