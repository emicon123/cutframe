/**
 * The preview overlay and layout (preview-manipulation.md §6): what the engine draws over the
 * paused picture, and what the UI hit-tests against.
 *
 * - `setPreviewOverlay` (fire-and-forget) carries the selection, the snapping guides of the
 *   current move and `devicePixelRatio`. It goes out at start-up (also after a webview reload,
 *   when the engine still has the old overlay), on every selection change, on a DPR change, and
 *   on a guide change at most once per animation frame.
 * - `previewLayout` events land in `previewStore.layout`; `getPreviewLayout` fills it once at
 *   start-up unless an event came first.
 */
import { commands, events, type PreviewGuide_Deserialize } from "@/bindings";
import { logError } from "@/ipc/errors";
import { watchDevicePixelRatio } from "@/lib/pixelRatio";
import { logTransportError } from "@/stores/playheadStore";
import { selectionStore } from "@/stores/selectionStore";

import { setPreviewLayout } from "./previewStore";

let guides: readonly PreviewGuide_Deserialize[] = [];
let frame: number | null = null;
let sentRatio = 1;

function sendOverlay(): void {
  if (frame !== null) cancelAnimationFrame(frame);
  frame = null;
  sentRatio = window.devicePixelRatio;
  commands
    .setPreviewOverlay({
      selected: [...selectionStore.getState().clips],
      guides: [...guides],
      pixelRatio: sentRatio,
    })
    .catch(logTransportError("setPreviewOverlay"));
}

const sameGuides = (a: readonly PreviewGuide_Deserialize[], b: readonly PreviewGuide_Deserialize[]) =>
  a.length === b.length && a.every((guide, i) => JSON.stringify(guide) === JSON.stringify(b[i]));

/** The guides of the current move (`[]` when it ends); sent at most once per animation frame. */
export function setPreviewGuides(next: readonly PreviewGuide_Deserialize[]): void {
  if (sameGuides(guides, next)) return;
  guides = next;
  frame ??= requestAnimationFrame(() => {
    frame = null;
    sendOverlay();
  });
}

/** Starts the overlay and layout sync; returns the cleanup. Call once from `App`. */
export function startPreviewSync(): () => void {
  let disposed = false;
  let received = false;
  let stopLayout: (() => void) | null = null;

  void events.previewLayout
    .listen((event) => {
      received = true;
      setPreviewLayout(event.payload);
    })
    .then(async (stop) => {
      if (disposed) {
        stop();
        return;
      }
      stopLayout = stop;
      const layout = await commands.getPreviewLayout();
      if (!received) setPreviewLayout(layout);
    })
    .catch(logError);

  let lastClips = selectionStore.getState().clips;
  const unsubscribe = selectionStore.subscribe((s) => {
    if (s.clips === lastClips) return;
    lastClips = s.clips;
    sendOverlay();
  });
  // A DPR change (another monitor, display scaling) also resizes the window on Windows; macOS
  // fires no `resize` for it, so watch the ratio too.
  const onResize = () => {
    if (window.devicePixelRatio !== sentRatio) sendOverlay();
  };
  window.addEventListener("resize", onResize);
  const stopRatio = watchDevicePixelRatio(onResize);
  sendOverlay();

  return () => {
    disposed = true;
    stopLayout?.();
    unsubscribe();
    window.removeEventListener("resize", onResize);
    stopRatio();
    if (frame !== null) cancelAnimationFrame(frame);
    frame = null;
    guides = [];
  };
}
