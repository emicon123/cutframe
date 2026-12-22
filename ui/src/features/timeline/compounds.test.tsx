import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type ClipSource_Serialize, type ClipView_Serialize, mockCommands } from "@/bindings";
import { openExportDialog, useExportStore } from "@/features/export/exportStore";
import { isRetimableItem, hasPicture } from "@/features/inspector/sections";
import { audio, clip, projectState, S, track, visual } from "@/features/inspector/testProject";
import { t } from "@/i18n";
import { playheadStore } from "@/stores/playheadStore";
import { type ProjectState, useProjectStore } from "@/stores/projectStore";
import { selectionStore, setSelection } from "@/stores/selectionStore";
import {
  EMPTY_RANGE,
  setLaneWidth,
  setRangeEnd,
  setViewport,
  timelineViewStore,
} from "@/stores/timelineViewStore";
import { useToastStore } from "@/stores/toastStore";
import { useUiStore } from "@/stores/uiStore";

import { CompoundBreadcrumb } from "./CompoundBreadcrumb";
import {
  combineSelection,
  combineState,
  compoundName,
  hasOwnSettings,
  isRetimedCompound,
  openCompoundClip,
  selectedCompound,
  uncombineSelection,
} from "./compounds";
import { freezeAtPlayhead } from "./editActions";
import { clipBadges, CURVE_BADGE, freezesCompound, reverseState } from "./retime";

const source = (
  overrides: Partial<Extract<ClipSource_Serialize, { kind: "compound" }>> = {},
): ClipSource_Serialize => ({
  kind: "compound",
  sourceIn: 0,
  speed: 100,
  reverse: false,
  contentDuration: 4 * S,
  clipCount: 3,
  ...overrides,
});
const drawn = (id: string, start: number, overrides: Partial<ClipView_Serialize> = {}) =>
  clip(id, { start: start * S, visual: visual(), ...overrides });
const compound = (id: string, start: number, overrides: Partial<ClipView_Serialize> = {}) =>
  drawn(id, start, { source: source(), ...overrides });

const crumbs = (...ids: string[]) => ids.map((id) => ({ clip: id, name: `Name ${id}` }));
const inside = (state: ProjectState, ...ids: string[]): ProjectState => ({
  ...state,
  project: { ...state.project, openCompounds: crumbs(...ids) },
});

/** A backend whose `openCompound` answers like Rust: a new state and a moved playhead. */
function mockBackend(tracks: ProjectState["project"]["tracks"], ...open: string[]) {
  let state = inside(projectState(tracks), ...open);
  const openCompound = vi.fn(({ path }: { path: string[] }) => {
    state = { ...inside(state, ...path), revision: state.revision + 1 };
    return null;
  });
  const combineClips = vi.fn<(args: { clips: string[]; name: string }) => string>(() => "new");
  const uncombineClip = vi.fn<(args: { clip: string }) => string[]>(() => ["a", "b"]);
  const insertFreezeFrame = vi.fn(() => "still");
  mockCommands({
    openCompound,
    combineClips,
    uncombineClip,
    insertFreezeFrame,
    getProject: () => state,
    getPlayback: () => ({
      time: 7 * S,
      state: "paused" as const,
      rate: 0,
      looping: false,
      droppedFrames: 0,
      seek: 9,
      target: { kind: "timeline" as const },
    }),
  });
  useProjectStore.setState({ state });
  return { openCompound, combineClips, uncombineClip, insertFreezeFrame };
}

const toast = () => useToastStore.getState().toasts.at(-1);

beforeEach(() => useToastStore.setState({ toasts: [] }));
afterEach(() => {
  cleanup();
  setSelection([]);
  useProjectStore.setState({ state: null });
  useExportStore.setState({ dialogOpen: false });
  useUiStore.setState({ recording: false });
  playheadStore.setState({ time: 0, seekGeneration: null });
});

describe("what a selection offers", () => {
  const tracks = [
    track("over", "video", [drawn("o", 0)]),
    track("main", "video", [drawn("a", 0), drawn("b", 2), compound("c", 4)]),
    track("s", "audio", [clip("snd", { link: "L" })]),
  ];

  it("combines clips that draw, with neighbours on the main track", () => {
    expect(combineState(tracks, "main", [])).toBeNull();
    expect(combineState(tracks, "main", ["snd"])).toBeNull();
    expect(combineState(tracks, "main", ["o"])).toBe("ready");
    expect(combineState(tracks, "main", ["o", "snd", "a", "b"])).toBe("ready");
    expect(combineState(tracks, "main", ["a", "c"])).toBe("notNeighbours");
  });

  it("acts on one selected compound", () => {
    expect(selectedCompound(tracks, ["a"])).toBeNull();
    expect(selectedCompound(tracks, ["a", "c"])).toBe("c");
    const two = [track("main", "video", [compound("c", 0), compound("d", 4)])];
    expect(selectedCompound(two, ["c", "d"])).toBeNull();
  });

  it("numbers a new name so that it is free", () => {
    const { name } = t.timeline.compound;
    expect(compoundName([])).toBe(name(1));
    expect(compoundName([name(1), "x", name(3)])).toBe(name(2));
  });

  it("knows a retimed compound and settings that go away with it", () => {
    expect(isRetimedCompound(compound("c", 0))).toBe(false);
    expect(isRetimedCompound(compound("c", 0, { source: source({ speed: 200 }) }))).toBe(true);
    expect(isRetimedCompound(compound("c", 0, { source: source({ reverse: true }) }))).toBe(true);
    expect(isRetimedCompound(compound("c", 0, { speedCurve: { points: [], map: [] } }))).toBe(true);
    expect(hasOwnSettings(compound("c", 0))).toBe(false);
    expect(hasOwnSettings(compound("c", 0, { audio: audio({ volume: { value: 0.5 } }) }))).toBe(true);
    expect(hasOwnSettings(compound("c", 0, { visual: visual({ fit: "fill" }) }))).toBe(true);
  });

  it("offers speed, reverse, crop and fit, and no freeze frame", () => {
    const clipC = compound("c", 4);
    const item = { clip: clipC, track: track("main", "video", [clipC]), media: null };
    expect(isRetimableItem(item)).toBe(true);
    expect(hasPicture(item)).toBe(true);
    expect(reverseState(tracks, new Map(), ["c"])).toEqual({ reversed: false });
    const project = { tracks, mainTrack: "main" };
    expect(freezesCompound(project, [], null, 5 * S)).toBe(true);
    expect(freezesCompound(project, [], null, S)).toBe(false);
    expect(freezesCompound(project, ["o"], "o", 5 * S)).toBe(false);
  });

  it("shows the number of clips, then the speed badges", () => {
    const count = t.timeline.compound.clips(3);
    expect(clipBadges({ source: source() })).toEqual([count]);
    expect(clipBadges({ source: source({ speed: 200, reverse: true }) })).toEqual([
      count,
      t.timeline.badges.speed("2"),
      t.timeline.badges.reverse,
    ]);
    expect(clipBadges({ source: source(), speedCurve: { points: [], map: [] } })).toEqual([
      count,
      CURVE_BADGE,
    ]);
  });
});

describe("combine and uncombine", () => {
  it("sends the localised free name and selects the compound", async () => {
    const taken = drawn("b", 2, { name: t.timeline.compound.name(1) });
    const { combineClips } = mockBackend([track("main", "video", [drawn("a", 0), taken])]);
    setSelection(["a", "b"]);
    await combineSelection();
    expect(combineClips.mock.calls[0]?.[0]).toEqual({ clips: ["a", "b"], name: t.timeline.compound.name(2) });
    expect(selectionStore.getState().clips).toEqual(["new"]);
  });

  it("says why main clips that are apart are not combined", async () => {
    const { combineClips } = mockBackend([
      track("main", "video", [drawn("a", 0), drawn("b", 2), drawn("c", 4)]),
    ]);
    setSelection(["a", "c"]);
    await combineSelection();
    expect(combineClips).not.toHaveBeenCalled();
    expect(toast()).toMatchObject({ tone: "info", detail: t.timeline.compound.notNeighbours });
  });

  it("selects the clips that come back, and names dropped settings only when there were some", async () => {
    const { uncombineClip } = mockBackend([track("main", "video", [compound("c", 0)])]);
    setSelection(["c"]);
    await uncombineSelection();
    expect(uncombineClip).toHaveBeenCalledOnce();
    expect(selectionStore.getState().clips).toEqual(["a", "b"]);
    expect(toast()).toBeUndefined();

    mockBackend([track("main", "video", [compound("c", 0, { visual: visual({ rotation: { value: 9 } }) })])]);
    setSelection(["c"]);
    await uncombineSelection();
    expect(toast()).toMatchObject({ detail: t.timeline.compound.settingsDropped });
  });

  it("explains the refusal for a retimed compound without asking Rust", async () => {
    const retimed = compound("c", 0, { source: source({ speed: 50 }) });
    const { uncombineClip } = mockBackend([track("main", "video", [retimed])]);
    setSelection(["c"]);
    await uncombineSelection();
    expect(uncombineClip).not.toHaveBeenCalled();
    expect(toast()).toMatchObject({ detail: t.timeline.compound.retimed });
  });

  it("explains that a compound has no frame to freeze", async () => {
    const { insertFreezeFrame } = mockBackend([track("main", "video", [compound("c", 0)])]);
    await freezeAtPlayhead();
    expect(insertFreezeFrame).not.toHaveBeenCalled();
    expect(toast()).toMatchObject({ detail: t.timeline.compound.openInstead });
  });
});

describe("the open timeline", () => {
  const tracks = [track("main", "video", [compound("c", 0), drawn("a", 4)])];

  it("opens a compound below the open one, and nothing for other clips", async () => {
    const { openCompound } = mockBackend(tracks, "outer");
    await openCompoundClip("a");
    expect(openCompound).not.toHaveBeenCalled();
    await openCompoundClip("c");
    expect(openCompound.mock.calls[0]?.[0]).toEqual({ path: ["outer", "c"] });
  });

  it("clears the selection and keeps scroll, zoom and range per timeline, whatever changed the path", () => {
    const main = projectState(tracks);
    useProjectStore.setState({ state: main });
    setLaneWidth(1000);
    const view = { scroll: 3 * S, flicksPerPixel: S / 50 };
    setViewport(view);
    setRangeEnd("in", S);
    setSelection(["a"]);

    useProjectStore.setState({ state: inside(main, "c") });
    expect(selectionStore.getState().clips).toEqual([]);
    expect(timelineViewStore.getState().range).toEqual(EMPTY_RANGE);
    expect(timelineViewStore.getState().viewport.scroll).toBe(0);
    const nested = { scroll: S, flicksPerPixel: S / 200 };
    setViewport(nested);

    useProjectStore.setState({ state: main });
    expect(timelineViewStore.getState()).toMatchObject({ viewport: view, range: { in: S, out: null } });
    useProjectStore.setState({ state: inside(main, "c") });
    expect(timelineViewStore.getState().viewport).toEqual(nested);

    // Another project starts clean.
    useProjectStore.setState({ state: { ...main, project: { ...main.project, id: "other" } } });
    expect(timelineViewStore.getState().range).toEqual(EMPTY_RANGE);
  });

  it("leaves the compound before the export dialog opens, with the main timeline's playhead", async () => {
    const { openCompound } = mockBackend(tracks, "c");
    const seen: unknown[] = [];
    const stop = useExportStore.subscribe((s) => {
      const open = useProjectStore.getState().state?.project.openCompounds.length;
      seen.push([s.dialogOpen, open, playheadStore.getState().time]);
    });
    await openExportDialog();
    stop();
    expect(openCompound.mock.calls[0]?.[0]).toEqual({ path: [] });
    expect(seen).toEqual([[true, 0, 7 * S]]);
    await openExportDialog();
    expect(openCompound).toHaveBeenCalledOnce();
  });

  it("keeps the export dialog closed when the compound cannot be left", async () => {
    mockBackend(tracks, "c");
    // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- an IpcError
    mockCommands({ openCompound: () => Promise.reject({ kind: "invalidEdit", message: "gesture" }) });
    await openExportDialog();
    expect(useExportStore.getState().dialogOpen).toBe(false);
    expect(toast()).toMatchObject({ tone: "error" });
  });
});

describe("CompoundBreadcrumb", () => {
  it("shows nothing on the main timeline", () => {
    mockBackend([]);
    render(<CompoundBreadcrumb />);
    expect(screen.queryByTestId("compound-breadcrumb")).toBeNull();
  });

  it("opens every level", async () => {
    const { openCompound } = mockBackend([], "x", "y");
    render(<CompoundBreadcrumb />);
    const level = (n: number) => screen.getByTestId(`compound-level-${n}`);
    expect(level(0).textContent).toBe(t.timeline.compound.main);
    expect(level(2).textContent).toBe("Name y");
    expect(level(2).getAttribute("aria-current")).toBe("location");
    fireEvent.click(level(1));
    await waitFor(() => expect(openCompound.mock.calls[0]?.[0]).toEqual({ path: ["x"] }));
    await waitFor(() => expect(screen.queryByTestId("compound-level-2")).toBeNull());
    fireEvent.click(level(0));
    await waitFor(() => expect(screen.queryByTestId("compound-breadcrumb")).toBeNull());
  });

  it("waits while a voiceover take runs", () => {
    mockBackend([], "x");
    useUiStore.setState({ recording: true });
    render(<CompoundBreadcrumb />);
    expect(screen.getByTestId<HTMLButtonElement>("compound-level-0").disabled).toBe(true);
  });
});
