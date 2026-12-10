/**
 * The chroma key's colour picker (F2.66, design `compositing.md` §4): "Pick" in the inspector arms
 * it for the selected clips; the next press on the preview picture reads the colour of the clip
 * under it (rendered alone, effects left out) and sets it as the key. Escape, a selection change
 * or a second click on "Pick" disarms it. UI-only state.
 */
import { createStore } from "zustand/vanilla";

import type { ClipId } from "@/bindings";
import type { Box, Point } from "@/features/preview/manipulate";

export const eyedropperStore = createStore<{
  /** The clips whose key the next pick sets, or `null` when not armed. */
  clips: readonly ClipId[] | null;
}>()(() => ({ clips: null }));

export function armEyedropper(clips: readonly ClipId[]): void {
  eyedropperStore.setState({ clips: [...clips] });
}

export function disarmEyedropper(): void {
  if (eyedropperStore.getState().clips !== null) eyedropperStore.setState({ clips: null });
}

/**
 * A window point (preview-window pixels) to a canvas pixel of a `canvas`-sized project shown in
 * `rect`; `null` outside the canvas.
 */
export function canvasPointAt(p: Point, rect: Box, canvas: { width: number; height: number }): Point | null {
  if (rect.width <= 0 || rect.height <= 0) return null;
  const x = ((p.x - rect.x) / rect.width) * canvas.width;
  const y = ((p.y - rect.y) / rect.height) * canvas.height;
  return x >= 0 && y >= 0 && x < canvas.width && y < canvas.height ? { x, y } : null;
}
