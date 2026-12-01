import { createStore } from "zustand/vanilla";

import type { ClipId } from "@/bindings";

/**
 * State of the "Replace media…" picker (F1.51, F3.75): the clip whose source is being replaced.
 * UI only; the dialog reads the clip from the project and sends one `replaceClipMedia`.
 */
export const replaceMediaStore = createStore<{ clip: ClipId | null }>()(() => ({ clip: null }));

/** Opens the picker for `clip` (null closes it). */
export function openReplaceMedia(clip: ClipId | null): void {
  replaceMediaStore.setState({ clip });
}

export function closeReplaceMedia(): void {
  replaceMediaStore.setState({ clip: null });
}
