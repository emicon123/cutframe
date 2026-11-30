/**
 * Which title the docked editor below the preview edits (design `text.md` §2). UI state only: the
 * content itself is always the model's (`ClipSource.text`), sent with `setText` gestures.
 */
import { createStore } from "zustand/vanilla";

import type { ClipId } from "@/bindings";

export type TextEditState = {
  /** The text clip being edited; `null` while the dock is closed. */
  clip: ClipId | null;
  /** Select the whole text when the editor opens (a new title's placeholder). */
  selectAll: boolean;
};

export const textEditStore = createStore<TextEditState>()(() => ({ clip: null, selectAll: false }));

/** Opens the docked editor on `clip` (adding text, double-click, Enter). */
export function openTextEditor(clip: ClipId, options: { selectAll?: boolean } = {}): void {
  textEditStore.setState({ clip, selectAll: options.selectAll ?? false });
}

export function closeTextEditor(): void {
  textEditStore.setState({ clip: null, selectAll: false });
}
