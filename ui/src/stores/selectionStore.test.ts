import { afterEach, describe, expect, it } from "vitest";

import { type ProjectState, useProjectStore } from "./projectStore";
import {
  clearSelection,
  selectAll,
  selectionStore,
  setCutSelection,
  setGapSelection,
  setSelection,
} from "./selectionStore";

const withClips = (revision: number, ids: string[]) =>
  ({
    revision,
    project: { tracks: [{ id: "t", locked: false, clips: ids.map((id) => ({ id })) }] },
  }) as unknown as ProjectState;

afterEach(() => {
  useProjectStore.setState({ state: null });
  clearSelection();
});

describe("selectionStore", () => {
  it("drops clips that no longer exist after a project change", () => {
    useProjectStore.getState().apply(withClips(1, ["a", "b"]));
    selectAll();
    expect(selectionStore.getState().clips).toEqual(["a", "b"]);
    useProjectStore.getState().apply(withClips(2, ["b"]));
    expect(selectionStore.getState().clips).toEqual(["b"]);
  });

  it("does not notify for an unchanged selection", () => {
    setSelection(["a"]);
    const before = selectionStore.getState();
    setSelection(["a"]);
    expect(selectionStore.getState()).toBe(before);
  });
});

describe("gap selection", () => {
  const withGap = (revision: number, start: number) =>
    ({
      revision,
      project: {
        tracks: [{ id: "t", kind: "video", locked: false, clips: [{ id: "a", start, duration: 10 }] }],
      },
    }) as unknown as ProjectState;

  it("replaces the clip selection and is replaced by it", () => {
    setSelection(["a"]);
    setGapSelection({ track: "t", at: 5 });
    expect(selectionStore.getState()).toEqual({ clips: [], gap: { track: "t", at: 5 }, cut: null });
    setSelection(["a"]);
    expect(selectionStore.getState().gap).toBeNull();
  });

  it("is kept while the gap exists and dropped once it is closed", () => {
    useProjectStore.getState().apply(withGap(1, 100));
    setGapSelection({ track: "t", at: 50 });
    useProjectStore.getState().apply(withGap(2, 60));
    expect(selectionStore.getState().gap).toEqual({ track: "t", at: 50 });
    useProjectStore.getState().apply(withGap(3, 0));
    expect(selectionStore.getState().gap).toBeNull();
  });
});

describe("cut selection", () => {
  const withCut = (revision: number, secondStart: number) =>
    ({
      revision,
      project: {
        tracks: [
          {
            id: "t",
            kind: "video",
            locked: false,
            clips: [
              { id: "a", start: 0, duration: 10 },
              { id: "b", start: secondStart, duration: 10 },
            ],
          },
        ],
      },
    }) as unknown as ProjectState;

  it("replaces clips and gap, and is replaced by them", () => {
    setSelection(["a"]);
    setCutSelection({ clip: "a" });
    expect(selectionStore.getState()).toEqual({ clips: [], gap: null, cut: { clip: "a" } });
    setGapSelection({ track: "t", at: 5 });
    expect(selectionStore.getState().cut).toBeNull();
    setCutSelection({ clip: "a" });
    setSelection(["b"]);
    expect(selectionStore.getState()).toEqual({ clips: ["b"], gap: null, cut: null });
  });

  it("is kept while the cut exists and dropped once the clips part", () => {
    useProjectStore.getState().apply(withCut(1, 10));
    setCutSelection({ clip: "a" });
    useProjectStore.getState().apply(withCut(2, 10));
    expect(selectionStore.getState().cut).toEqual({ clip: "a" });
    useProjectStore.getState().apply(withCut(3, 20));
    expect(selectionStore.getState().cut).toBeNull();
  });
});
