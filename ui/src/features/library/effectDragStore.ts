/**
 * A drag of a filter or `adjust` tile from the library to the timeline (task 0540), done with
 * pointer events like media drags (`mediaDragStore`): WebView2 delivers no HTML5 drag-and-drop
 * inside the page while native file drop is on. A vanilla store, so the drag chip follows the
 * pointer without React renders.
 */
import { createStore } from "zustand/vanilla";

import type { LibraryDrag } from "./effects";

export type EffectDrag = LibraryDrag & {
  /** The package's name in the UI language, for the chip. */
  name: string;
  /** Client (viewport) CSS pixels. */
  x: number;
  y: number;
};

export const effectDragStore = createStore<{ drag: EffectDrag | null }>()(() => ({ drag: null }));

/** Takes a finished drag; returns true when it consumed it (the pointer was over the zone). */
export type EffectDropZone = (drag: EffectDrag) => boolean;

const zones = new Set<EffectDropZone>();

export function registerEffectDropZone(zone: EffectDropZone): () => void {
  zones.add(zone);
  return () => zones.delete(zone);
}

export function startEffectDrag(drag: EffectDrag): void {
  effectDragStore.setState({ drag });
}

export function moveEffectDrag(x: number, y: number): void {
  const { drag } = effectDragStore.getState();
  if (drag) effectDragStore.setState({ drag: { ...drag, x, y } });
}

/** Ends the drag (pointer up) and hands it to the first zone that takes it. */
export function finishEffectDrag(): boolean {
  const { drag } = effectDragStore.getState();
  if (!drag) return false;
  effectDragStore.setState({ drag: null });
  for (const zone of zones) if (zone(drag)) return true;
  return false;
}

/** Escape, blur or a lost pointer: drop nothing. */
export function cancelEffectDrag(): void {
  if (effectDragStore.getState().drag) effectDragStore.setState({ drag: null });
}
