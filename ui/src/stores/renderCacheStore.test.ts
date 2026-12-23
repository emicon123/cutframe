import { afterEach, beforeEach, describe, expect, it } from "vitest";

import type { RenderCacheRange, RenderCacheState } from "@/bindings";
import { projectState } from "@/features/inspector/testProject";

import { type ProjectState, useProjectStore } from "./projectStore";
import {
  applyRenderCache,
  initialRenderCacheState,
  renderCacheStore,
  shownRenderCache,
} from "./renderCacheStore";

const ranges = (state: RenderCacheState): RenderCacheRange[] => [{ start: 0, end: 10, state }];

/** The project at `revision` after `edits` history entries. */
function at(
  revision: number,
  edits: number,
  { id = "p", open = [] as string[], dirty = true, current = edits } = {},
): ProjectState {
  const state = projectState([], revision);
  return {
    ...state,
    dirty,
    history: {
      ...state.history,
      current,
      entries: Array.from({ length: edits }, () => ({ label: "addTrack" })),
    },
    project: { ...state.project, id, openCompounds: open.map((clip) => ({ clip, name: clip })) },
  };
}
const show = (state: ProjectState) => useProjectStore.getState().apply(state);

beforeEach(() => {
  show(at(5, 1));
  applyRenderCache({ projectRevision: 5, ranges: ranges("needed") });
});
afterEach(() => {
  useProjectStore.setState({ state: null });
  renderCacheStore.setState(initialRenderCacheState);
});

describe("applyRenderCache", () => {
  it("ignores an older view and takes a later one of the same revision", () => {
    applyRenderCache({ projectRevision: 4, ranges: [] });
    expect(shownRenderCache().ranges).toEqual(ranges("needed"));
    applyRenderCache({ projectRevision: 5, ranges: ranges("ready") });
    expect(shownRenderCache()).toEqual({ ranges: ranges("ready"), stale: false });
  });
});

describe("shownRenderCache", () => {
  it("is stale from an edit or undo until the view of the new revision", () => {
    show(at(6, 2));
    expect(shownRenderCache()).toEqual({ ranges: ranges("needed"), stale: true });
    applyRenderCache({ projectRevision: 6, ranges: ranges("ready") });
    expect(shownRenderCache().stale).toBe(false);
    show(at(7, 2, { current: 1 }));
    expect(shownRenderCache()).toEqual({ ranges: ranges("ready"), stale: true });
  });

  it("is stale during a gesture, which adds no history entry", () => {
    show(at(6, 1));
    expect(shownRenderCache().stale).toBe(true);
  });

  it("stays current after a save, and stale when it was stale", () => {
    show(at(6, 1, { dirty: false }));
    expect(shownRenderCache().stale).toBe(false);
    show(at(7, 2));
    show(at(8, 2, { dirty: false }));
    expect(shownRenderCache().stale).toBe(true);
    applyRenderCache({ projectRevision: 7, ranges: [] });
    expect(shownRenderCache().stale).toBe(false);
  });

  it("shows no ranges of another project", () => {
    show(at(6, 0, { id: "other", dirty: false }));
    expect(shownRenderCache()).toEqual({ ranges: [], stale: true });
    // A late event about the project that was closed.
    applyRenderCache({ projectRevision: 5, ranges: ranges("ready") });
    expect(shownRenderCache().ranges).toEqual([]);
    applyRenderCache({ projectRevision: 6, ranges: ranges("ready") });
    expect(shownRenderCache()).toEqual({ ranges: ranges("ready"), stale: false });
  });

  it("shows no ranges of the timeline outside or inside a compound clip", () => {
    show(at(6, 1, { open: ["c"] }));
    expect(shownRenderCache().ranges).toEqual([]);
    applyRenderCache({ projectRevision: 6, ranges: ranges("ready") });
    show(at(7, 2, { open: ["c"] }));
    expect(shownRenderCache()).toEqual({ ranges: ranges("ready"), stale: true });
    show(at(8, 2));
    expect(shownRenderCache().ranges).toEqual([]);
  });
});
