import { createStore } from "zustand/vanilla";

import type { ClipId } from "@/bindings";
import { type GapSelection, locateGap } from "@/features/timeline/gap";
import { allClips, pruneSelection } from "@/features/timeline/selection";
import { type CutSelection, locateCut } from "@/features/timeline/transitions";
import { timelineKey } from "@/stores/openTimeline";
import { useProjectStore } from "@/stores/projectStore";

/**
 * Selected clips, one selected gap (timeline design §6.1) or one selected cut (its transition,
 * task 0550). UI-only view state: not in the model, not in history, not saved. A vanilla store,
 * like `playheadStore`, so the timeline canvas redraws without React renders. Every command takes
 * the clip ids (or the gap) explicitly. Selecting one kind clears the others.
 */
export const selectionStore = createStore<{
  clips: readonly ClipId[];
  gap: GapSelection | null;
  /** The cut after a clip of a video track, with or without a transition. */
  cut: CutSelection | null;
}>()(() => ({
  clips: [],
  gap: null,
  cut: null,
}));

export function setSelection(clips: readonly ClipId[]) {
  const { clips: current, gap, cut } = selectionStore.getState();
  if (
    gap === null &&
    cut === null &&
    current.length === clips.length &&
    current.every((id, i) => id === clips[i])
  )
    return;
  selectionStore.setState({ clips, gap: null, cut: null });
}

/** Selects the gap that contains `gap.at` on `gap.track` (and no clips). */
export function setGapSelection(gap: GapSelection) {
  const current = selectionStore.getState().gap;
  if (current?.track === gap.track && current.at === gap.at) return;
  selectionStore.setState({ clips: [], gap, cut: null });
}

/** Selects the cut after `cut.clip` (and no clips or gap). */
export function setCutSelection(cut: CutSelection) {
  if (selectionStore.getState().cut?.clip === cut.clip) return;
  selectionStore.setState({ clips: [], gap: null, cut });
}

export function clearSelection() {
  setSelection([]);
}

/** Ctrl+A: every clip on an unlocked track. */
export function selectAll() {
  setSelection(allClips(useProjectStore.getState().state?.project.tracks ?? []));
}

// After every `project-changed`, drop ids that no longer exist, and the gap once it is closed or
// filled, so undo, delete or opening another project never leaves ghost selections.
useProjectStore.subscribe((s, previous) => {
  const { clips, gap, cut } = selectionStore.getState();
  if (clips.length === 0 && gap === null && cut === null) return;
  // Another timeline is open (a compound clip opened or left, also by undo): nothing carries over.
  if (timelineKey(s.state) !== timelineKey(previous.state)) {
    clearSelection();
    return;
  }
  const tracks = s.state?.project.tracks ?? [];
  const kept = pruneSelection(tracks, clips);
  const keptGap = gap && locateGap(tracks, gap) ? gap : null;
  const keptCut = cut && locateCut(tracks, cut.clip) ? cut : null;
  if (kept !== clips || keptGap !== gap || keptCut !== cut)
    selectionStore.setState({ clips: kept, gap: keptGap, cut: keptCut });
});
