import { createStore } from "zustand/vanilla";

import { type KeyMark, sameMark } from "@/features/keyframes/keyframes";
import { selectionStore } from "@/stores/selectionStore";

/**
 * Selected keyframe diamonds on the timeline (F2.58): one mark per clip and clip-local time,
 * standing for every property's keyframe there. UI-only view state like `selectionStore`: not in
 * the model or history. Marks belong to selected clips; a mark whose keyframes are gone (undo, a
 * move) names nothing and is ignored by the commands (`refsForMarks`).
 */
export const keyframeSelectionStore = createStore<{ marks: readonly KeyMark[] }>()(() => ({ marks: [] }));

export function setKeyframeSelection(marks: readonly KeyMark[]) {
  const current = keyframeSelectionStore.getState().marks;
  if (current.length === marks.length && current.every((mark, i) => marks[i] && sameMark(mark, marks[i])))
    return;
  keyframeSelectionStore.setState({ marks });
}

export function clearKeyframeSelection() {
  setKeyframeSelection([]);
}

// Marks of clips that are no longer selected are dropped.
selectionStore.subscribe((s) => {
  const { marks } = keyframeSelectionStore.getState();
  if (marks.length === 0) return;
  const selected = new Set(s.clips);
  const kept = marks.filter((mark) => selected.has(mark.clip));
  if (kept.length !== marks.length) keyframeSelectionStore.setState({ marks: kept });
});
