/**
 * `window.__cutframeE2E` (design `e2e-testing.md` §4): what e2e specs and agents read from the
 * running app. Loaded by `main.tsx` only in a `VITE_E2E=1` build, so normal builds contain none
 * of it. Read-only except the dialog queue: specs change the project through the UI or the
 * tauri-specta commands, never through this object.
 */
import type { TransportStateView } from "@/bindings";
import { type DialogAnswer, type DialogRequest, dialogQueue } from "@/lib/dialogs";
import { playheadStore } from "@/stores/playheadStore";
import { type ProjectState, useProjectStore } from "@/stores/projectStore";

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
  };
}

export function installE2EHooks(): void {
  window.__cutframeE2E = createE2EHooks();
}
