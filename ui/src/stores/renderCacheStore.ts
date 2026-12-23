import { createStore } from "zustand/vanilla";

import type { RenderCacheRange, RenderCacheView } from "@/bindings";
import { timelineKey } from "@/stores/openTimeline";
import { type ProjectState, useProjectStore } from "@/stores/projectStore";

export type RenderCacheStoreState = {
  /** The latest view from Rust; `null` before the first one. */
  view: RenderCacheView | null;
  /** The project revision that opened the timeline shown now. Older views are of another one. */
  timelineRevision: number;
  /** The project revision of the last edit. The ranges of older views may be out of date. */
  editRevision: number;
};

export const initialRenderCacheState: RenderCacheStoreState = {
  view: null,
  timelineRevision: 0,
  editRevision: 0,
};

/**
 * Mirror of Rust's render cache: the heavy parts of the open timeline and which of them are
 * rendered for the preview (`performance.md` §4.4). A vanilla store like `timelineViewStore`: only
 * the canvas reads it, so nothing in React renders when a part gets ready.
 */
export const renderCacheStore = createStore<RenderCacheStoreState>()(() => initialRenderCacheState);

/**
 * Takes over a view unless a newer one was applied. One project revision has many views (parts get
 * ready one by one), so one of the same revision replaces the last.
 */
export function applyRenderCache(view: RenderCacheView): void {
  const current = renderCacheStore.getState().view;
  if (current && view.projectRevision < current.projectRevision) return;
  renderCacheStore.setState({ view });
}

/** What the timeline shows of the render cache. */
export type ShownRenderCache = {
  /** Of the open timeline, in time order; empty while the view is of another timeline. */
  ranges: readonly RenderCacheRange[];
  /** The timeline was edited after the ranges were computed. */
  stale: boolean;
};

const NO_RANGES: readonly RenderCacheRange[] = [];

export function shownRenderCache(state = renderCacheStore.getState()): ShownRenderCache {
  const { view, timelineRevision, editRevision } = state;
  if (!view) return { ranges: NO_RANGES, stale: false };
  return {
    ranges: view.projectRevision < timelineRevision ? NO_RANGES : view.ranges,
    stale: view.projectRevision < editRevision,
  };
}

/**
 * `next` differs from `previous` only by a save, which gives the project a new revision too. Rust
 * does not look at the timeline again then, so its view keeps the older revision. An open gesture
 * makes the project dirty, so its steps never count as a save.
 */
function onlySaved(previous: ProjectState, next: ProjectState): boolean {
  return (
    !next.dirty &&
    next.history.current === previous.history.current &&
    next.history.entries.length === previous.history.entries.length
  );
}

useProjectStore.subscribe(({ state: next }, { state: previous }) => {
  if (!next || next.revision === previous?.revision) return;
  const { revision } = next;
  if (!previous) {
    renderCacheStore.setState({ editRevision: revision });
  } else if (next.project.id !== previous.project.id || timelineKey(next) !== timelineKey(previous)) {
    renderCacheStore.setState({ timelineRevision: revision, editRevision: revision });
  } else if (!onlySaved(previous, next)) {
    renderCacheStore.setState({ editRevision: revision });
  }
});
