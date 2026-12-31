/**
 * `window.__cutframeE2E` (design `e2e-testing.md` §4): what e2e specs and agents read from the
 * running app. Loaded by `main.tsx` only in a `VITE_E2E=1` build, so normal builds contain none
 * of it. Read-only except the dialog queue: specs change the project through the UI or the
 * tauri-specta commands, never through this object.
 */
import type { RenderCacheRange, TransportStateView } from "@/bindings";
import type { Box, Point } from "@/features/preview/manipulate";
import { usePreviewStore } from "@/features/preview/previewStore";
import { type DialogAnswer, type DialogRequest, dialogQueue } from "@/lib/dialogs";
import { playheadStore } from "@/stores/playheadStore";
import { type ProjectState, useProjectStore } from "@/stores/projectStore";
import { renderCacheStore, shownRenderCache } from "@/stores/renderCacheStore";

import { createTimelineGeometryHooks, type TimelineGeometryHooks } from "./timelineGeometry";

export type CutframeE2E = {
  /** Bumped when this shape changes incompatibly. */
  version: 1;
  /** Answers for the next native dialogs, taken in order (`lib/dialogs.ts`). */
  dialogs: {
    push(...answers: DialogAnswer[]): void;
    /** Drops pending answers and the request log. */
    clear(): void;
    pending(): DialogAnswer[];
    requests(): DialogRequest[];
  };
  timeline: TimelineGeometryHooks;
  /** The latest `ProjectState` from Rust as the UI holds it; `null` before the first one. */
  snapshot(): ProjectState | null;
  /** The timeline playhead (flicks) and transport state as the UI holds them. */
  playhead(): { time: number; state: TransportStateView; rate: number };
  /**
   * The paused preview's layout as the UI holds it, in preview-window pixels (physical, from the
   * top left of the preview picture): the canvas rectangle and the tracking box's source-UV
   * mapping (`origin + u * uAxis + v * vAxis`), with `devicePixelRatio` to turn them into CSS
   * pixels.
   */
  preview(): {
    dpr: number;
    canvasRect: Box;
    region: { clip: string; origin: Point; u: Point; v: Point } | null;
    /** The same mapping for the clip whose mask or body box has its handles shown. */
    mask: { clip: string; origin: Point; u: Point; v: Point } | null;
    /** The face boxes drawn (task 0775): their corners in the same pixels. */
    faces: readonly { region: string; corners: readonly Point[] }[];
  };
  /**
   * The strip on the ruler: the heavy parts of the open timeline (flicks, in time order) and
   * whether each is `needed`, `rendering` or `ready`. `stale`: the timeline was edited after the
   * project revision they were computed for, and the strip is dimmed. `null` before the first view.
   */
  renderCache(): { projectRevision: number; stale: boolean; ranges: readonly RenderCacheRange[] } | null;
};

declare global {
  interface Window {
    __cutframeE2E?: CutframeE2E;
  }
}

export function createE2EHooks(): CutframeE2E {
  return {
    version: 1,
    dialogs: dialogQueue,
    timeline: createTimelineGeometryHooks(),
    snapshot: () => useProjectStore.getState().state,
    playhead: () => {
      const { time, state, rate } = playheadStore.getState();
      return { time, state, rate };
    },
    preview: () => {
      const { layout } = usePreviewStore.getState();
      return {
        dpr: window.devicePixelRatio,
        canvasRect: layout.canvasRect,
        region: layout.region ?? null,
        mask: layout.mask,
        faces: layout.faces ?? [],
      };
    },
    renderCache: () => {
      const { view } = renderCacheStore.getState();
      return view && { projectRevision: view.projectRevision, ...shownRenderCache() };
    },
  };
}

export function installE2EHooks(): void {
  window.__cutframeE2E = createE2EHooks();
}
