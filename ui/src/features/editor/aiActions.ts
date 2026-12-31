/** What the AI menu opens besides the registry's other actions (the features live in their panels). */
import type { ClipId } from "@/bindings";
import { canCutOut } from "@/features/cutout/cutoutStore";
import {
  autoReframe,
  canAnalyse,
  framingDisabledReason,
  useFramingStore,
} from "@/features/framing/framingStore";
import { hasCommon, inspectorItems, isText } from "@/features/inspector/sections";
import { canTrackObjects } from "@/features/tracking/objectTracking";
import { canUpscale } from "@/features/upscale/upscale";
import { type ProjectState, useProjectStore } from "@/stores/projectStore";
import { selectionStore } from "@/stores/selectionStore";
import { useUiStore } from "@/stores/uiStore";

import { openPanel } from "./layout";

/** Which AI functions apply to the selected clips; the rules of the clip menu and the inspector. */
export type AiFlags = {
  canReframe: boolean;
  canRemoveBackground: boolean;
  canRetouch: boolean;
  canRemoveObject: boolean;
  canUpscale: boolean;
  canReadAloud: boolean;
};

export const NO_AI_FLAGS: AiFlags = {
  canReframe: false,
  canRemoveBackground: false,
  canRetouch: false,
  canRemoveObject: false,
  canUpscale: false,
  canReadAloud: false,
};

export function aiFlags(state: ProjectState | null, selected: readonly ClipId[]): AiFlags {
  const items = state ? inspectorItems(state.project, selected) : [];
  if (items.length === 0) return NO_AI_FLAGS;
  return {
    canReframe: hasCommon(items, canAnalyse),
    canRemoveBackground: hasCommon(items, canCutOut),
    canRetouch: hasCommon(items, canCutOut),
    canRemoveObject: items.filter(canTrackObjects).length === 1,
    canUpscale: items.filter(canUpscale).length === 1,
    canReadAloud: hasCommon(items, isText),
  };
}

/** The selected clips that can be analysed (video files). */
function selectedVideos() {
  const state = useProjectStore.getState().state;
  return state ? inspectorItems(state.project, selectionStore.getState().clips).filter(canAnalyse) : [];
}

/** The one selected video clip, which *Highlights* starts with. */
export function selectedVideo(): ClipId | null {
  const [video, ...others] = selectedVideos();
  return video && others.length === 0 ? video.clip.id : null;
}

export function reframeSelection(): void {
  const videos = selectedVideos();
  if (videos.length === 0 || framingDisabledReason(videos, useFramingStore.getState().reframe) !== null)
    return;
  void autoReframe(
    videos.map((item) => item.clip.id),
    null,
  );
}

/** Opens the inspector with one of its sections in view. */
export function showInspectorSection(
  section: "cutout" | "retouch" | "removal" | "upscale" | "readAloud",
): void {
  openPanel("inspector");
  const ui = useUiStore.getState();
  if (section === "cutout") ui.setCutoutRequested(true);
  else if (section === "retouch") ui.setRetouchRequested(true);
  else if (section === "removal") ui.setRemovalRequested(true);
  else if (section === "upscale") ui.setUpscaleRequested(true);
  else ui.setReadAloudRequested(true);
}

/** Opens the media panel with its search set to what the pictures show (F4.22). */
export function showContentSearch(): void {
  const ui = useUiStore.getState();
  ui.setLeftTab("media");
  ui.setMediaSearch("content");
  openPanel("mediaBin");
}
