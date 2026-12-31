/** What the timeline's right-click menu lists (F1.56): registry actions plus replace media. */
import type { ClipId, SplitLayout } from "@/bindings";
import type { ActionId } from "@/features/editor/actions";

/** The clip that was right-clicked, or an empty lane spot. */
export type MenuTarget = { kind: "clip"; clip: ClipId } | { kind: "lane" };

export type MenuEntry =
  | ActionId
  | "rename-clip"
  | "read-aloud"
  | "beats"
  | "auto-reframe"
  | "scene-cuts"
  | "auto-highlights"
  | "remove-object"
  | "upscale"
  | "split-screen"
  | "render-preview"
  | "clear-preview"
  | "-";

const CLIP_MENU: readonly MenuEntry[] = [
  "split",
  "freeze-frame",
  "reverse",
  "-",
  "cut",
  "copy",
  "paste",
  "duplicate",
  "-",
  "copy-attributes",
  "paste-attributes",
  "-",
  "split-screen",
  "-",
  "rename-clip",
  "replace-media",
  "read-aloud",
  "beats",
  "auto-reframe",
  "scene-cuts",
  "auto-highlights",
  "remove-object",
  "upscale",
  "-",
  "group",
  "ungroup",
  "combine",
  "uncombine",
  "open-compound",
  "-",
  "link-toggle",
  "detach-audio",
  "sync-by-audio",
  "-",
  "delete",
  "ripple-delete",
];

const LANE_MENU: readonly MenuEntry[] = [
  "paste",
  "split",
  "-",
  "add-adjustment-layer",
  "-",
  "select-all",
  "-",
  "render-preview",
  "clear-preview",
];

/** The split-screen layouts (F2.69) by the number of clips they place. */
export const SPLIT_LAYOUTS: readonly { layout: SplitLayout; clips: number }[] = [
  { layout: "sideBySide", clips: 2 },
  { layout: "topBottom", clips: 2 },
  { layout: "threeColumns", clips: 3 },
  { layout: "oneTwo", clips: 3 },
  { layout: "grid", clips: 4 },
];

/** The layouts for `count` selected clips that draw. */
export function splitLayoutsFor(count: number): SplitLayout[] {
  return SPLIT_LAYOUTS.filter((entry) => entry.clips === count).map((entry) => entry.layout);
}

/** The entries of the menu for a right-click on a clip or on an empty lane spot. */
export function contextMenuItems(target: MenuTarget["kind"]): readonly MenuEntry[] {
  return target === "clip" ? CLIP_MENU : LANE_MENU;
}
