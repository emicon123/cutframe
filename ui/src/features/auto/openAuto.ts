/** The menu entries that open the *Auto* tab (design `auto-highlights-edit.md` §2). */
import type { ClipId, MediaId, MediaView_Serialize } from "@/bindings";
import { openPanel } from "@/features/editor/layout";
import { type AutoMode, useUiStore } from "@/stores/uiStore";

import { chooseAutoEditMedia } from "./autoEditStore";
import { chooseHighlightClip } from "./highlightStore";

/** Also the AI menu: the tab says what to select when there is nothing to work on yet. */
export function showAuto(mode: AutoMode): void {
  const { setAutoMode, setLeftTab } = useUiStore.getState();
  setAutoMode(mode);
  setLeftTab("auto");
  openPanel("mediaBin");
}

/** Clip menu → *Auto highlights…*. */
export function showHighlights(clip: ClipId): void {
  chooseHighlightClip(clip);
  showAuto("highlights");
}

/** Media menu → *Auto edit…*: `ids` of `media`, which is in the order of the panel. */
export function showAutoEdit(media: readonly MediaView_Serialize[], ids: readonly MediaId[]): void {
  chooseAutoEditMedia(media, ids);
  showAuto("edit");
}
