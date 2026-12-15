import { commands, events, type PreviewCursor, type PreviewPointer } from "@/bindings";

/**
 * Native preview input on Windows (ADR-0005 amendment 2026-12-15, preview-manipulation §6.1).
 *
 * The native preview window captures the mouse itself and the shell emits `preview-pointer`. This
 * adapter re-dispatches each one as an (untrusted) DOM event on the preview slot, so it bubbles to
 * the picture element `pointer.ts` listens on and the state machine stays the same as with DOM
 * input. It also mirrors the CSS cursor `pointer.ts` writes on the picture element to the native
 * cursor (`setPreviewCursor`), since the native window covers the DOM's cursor.
 *
 * Returns a detach function: stops listening and resets the native cursor.
 */
export function attachNativeInput(slot: HTMLElement, picture: HTMLElement): () => void {
  let disposed = false;
  let unlisten: (() => void) | null = null;

  void events.previewPointer
    .listen(({ payload }) => {
      if (!disposed) dispatchPointer(slot, payload);
    })
    .then((stop) => {
      if (disposed) stop();
      else unlisten = stop;
    });

  let cursor: PreviewCursor = "default";
  const syncCursor = () => {
    const next = previewCursor(picture.style.cursor);
    if (next === cursor) return;
    cursor = next;
    void commands.setPreviewCursor(next);
  };
  const observer = new MutationObserver(syncCursor);
  observer.observe(picture, { attributes: true, attributeFilter: ["style"] });
  syncCursor();

  return () => {
    disposed = true;
    unlisten?.();
    observer.disconnect();
    if (cursor !== "default") void commands.setPreviewCursor("default");
  };
}

/** Client (CSS) position of a preview-window physical position, relative to the slot's origin. */
export function clientPoint(slot: HTMLElement, x: number, y: number): { x: number; y: number } {
  const dpr = window.devicePixelRatio || 1;
  const box = slot.getBoundingClientRect();
  // The slot's physical origin exactly as `setPreviewRect` reported it (PreviewArea).
  return {
    x: (Math.round(box.left * dpr) + x) / dpr,
    y: (Math.round(box.top * dpr) + y) / dpr,
  };
}

const POINTER_TYPES = {
  down: "pointerdown",
  move: "pointermove",
  up: "pointerup",
  cancel: "pointercancel",
} as const;

function dispatchPointer(slot: HTMLElement, input: PreviewPointer): void {
  const client = clientPoint(slot, input.x, input.y);
  const init: MouseEventInit = {
    bubbles: true,
    cancelable: true,
    clientX: client.x,
    clientY: client.y,
    button: input.button,
    buttons: input.buttons,
    ctrlKey: input.ctrl,
    shiftKey: input.shift,
    altKey: input.alt,
    metaKey: input.meta,
  };
  switch (input.kind) {
    case "wheel":
      slot.dispatchEvent(new WheelEvent("wheel", { ...init, deltaY: input.deltaY ?? 0, deltaMode: 0 }));
      return;
    case "dblclick":
      slot.dispatchEvent(new MouseEvent("dblclick", { ...init, button: 0, detail: 2 }));
      return;
    default:
      // What a DOM press would do: a focused inspector field commits, shortcuts reach the window.
      if (input.kind === "down" && document.activeElement instanceof HTMLElement) {
        document.activeElement.blur();
      }
      slot.dispatchEvent(
        new PointerEvent(POINTER_TYPES[input.kind], {
          ...init,
          button: input.kind === "move" ? -1 : input.button,
          pointerId: 1,
          pointerType: "mouse",
          isPrimary: true,
        }),
      );
  }
}

const CURSORS: Record<string, PreviewCursor> = {
  move: "move",
  crosshair: "crosshair",
  grab: "grab",
  grabbing: "grabbing",
  "ew-resize": "ewResize",
  "ns-resize": "nsResize",
  "nwse-resize": "nwseResize",
  "nesw-resize": "neswResize",
  "not-allowed": "notAllowed",
};

/** Maps a CSS `cursor` value to a native preview cursor; `""` and unknown values are the arrow. */
export function previewCursor(css: string): PreviewCursor {
  const value = css.trim();
  // The rotation handle's cursor is an image (`url(...)` with a keyword fallback).
  if (value.startsWith("url(")) return "rotate";
  return CURSORS[value] ?? "default";
}
