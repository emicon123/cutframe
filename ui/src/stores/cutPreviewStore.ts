/**
 * Spans of the open timeline a panel is about to cut (pauses, filler words), shaded on the
 * timeline while they are reviewed. View state only: nothing is cut until its command runs.
 */
import { useEffect } from "react";
import { createStore } from "zustand/vanilla";

import type { TimeRange } from "@/bindings";

const NONE: readonly TimeRange[] = [];

export const cutPreviewStore = createStore<{ ranges: readonly TimeRange[] }>()(() => ({ ranges: NONE }));

/** Shades `ranges` (in time order) while the calling component is on screen. */
export function useCutPreview(ranges: readonly TimeRange[]): void {
  useEffect(() => {
    if (ranges.length === 0) return;
    cutPreviewStore.setState({ ranges });
    return () => cutPreviewStore.setState({ ranges: NONE });
  }, [ranges]);
}
