import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { mockCommands, type TrackView_Serialize } from "@/bindings";
import {
  beatProgress,
  canShorten,
  clipBeats,
  finishDetection,
  rememberBeatReport,
  tempoOf,
  useBeatStore,
} from "@/features/beats/beatStore";
import { BEAT_MARKER_COLOR } from "@/features/timeline/beatMarker";
import { t } from "@/i18n";
import { jobResults } from "@/ipc/jobResults";
import { useToastStore } from "@/stores/toastStore";
import { useUiStore } from "@/stores/uiStore";

import { BeatsSection } from "./BeatsSection";
import { clip, projectState, S, track, visual } from "./testProject";

const tb = t.inspector.beats;
const beat = (seconds: number) => ({
  id: `m${seconds}`,
  time: seconds * S,
  label: "",
  color: BEAT_MARKER_COLOR,
});
const note = { id: "n", time: S / 4, label: "drop", color: "#ff0000ff" };

const picture = track("main", "video", [clip("film", { visual: visual() })]);
const song = (markers: ReturnType<typeof beat>[], link: string | null = null) =>
  track("music", "audio", [clip("song", { markers, link })]);

let calls: unknown[];
let cut: () => unknown;
const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));
const toasts = () => useToastStore.getState().toasts;

function show(music: TrackView_Serialize, main = picture) {
  const { project } = projectState([main, music]);
  const targets = music.clips.map((each) => ({ clip: each, track: music, media: null }));
  render(<BeatsSection targets={targets} project={{ ...project, mainTrack: "main" }} />);
}

beforeEach(() => {
  calls = [];
  cut = () => ({ cuts: 3, tooShort: 0 });
  mockCommands({
    startBeatDetection: (args) => (calls.push(["detect", args]), "beats-1"),
    clearBeats: (args) => (calls.push(["clear", args]), null),
    cutToBeats: (args) => (calls.push(["cut", args]), cut() as never),
    cancelJob: (args) => (calls.push(["cancel", args]), null),
  });
});

afterEach(() => {
  useBeatStore.setState(useBeatStore.getInitialState(), true);
  useToastStore.setState({ toasts: [] });
  useUiStore.setState({ beatsRequested: false });
});

describe("BeatsSection (F3.20, F3.21)", () => {
  it("detects the beats, shows the progress and cancels without a toast", async () => {
    show(song([]));
    expect(screen.queryByTestId("beats-cut")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: tb.detect }));
    await settle();
    expect(calls).toEqual([["detect", { clip: "song" }]]);
    act(() => beatProgress({ jobId: "beats-1", stage: "detectingBeats", progress: 0.5 }));
    expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe("50");
    fireEvent.click(screen.getByTestId("beats-progress-cancel"));
    await settle();
    expect(calls.at(-1)).toEqual(["cancel", { id: "beats-1" }]);
    jobResults.finished({ jobId: "beats-1", result: { Err: { kind: "cancelled", message: "" } } });
    await settle();
    expect(screen.getByTestId("beats-detect")).toBeEnabled();
    expect(toasts()).toEqual([]);
  });

  it("says how many beats were found, or that there are none", () => {
    rememberBeatReport({ jobId: "a", clip: "song", beats: 240, bpm: 119.8 });
    finishDetection("a", null);
    rememberBeatReport({ jobId: "b", clip: "song", beats: 0, bpm: null });
    finishDetection("b", null);
    finishDetection("c", { kind: "stale", message: "" });
    expect(toasts()).toMatchObject([
      { text: tb.found(240), detail: tb.tempo(120) },
      { text: tb.none, detail: tb.noneHint },
      { text: tb.failed, detail: tb.clipChanged },
    ]);
  });

  it("counts only beat markers, and removes them", async () => {
    show(song([beat(0), note, beat(0.5), beat(1)]));
    expect(screen.getByTestId("beats-count").textContent).toBe(`${tb.count(3)} · ${tb.tempo(120)}`);
    fireEvent.click(screen.getByRole("button", { name: tb.clear }));
    await settle();
    expect(calls).toEqual([["clear", { clip: "song" }]]);
  });

  it("cuts on every n-th beat, counted from a beat inside the step", async () => {
    show(song([beat(0), beat(0.5)]));
    fireEvent.change(screen.getByLabelText(tb.from), { target: { value: "3" } });
    fireEvent.change(screen.getByLabelText(tb.every), { target: { value: "2" } });
    expect(screen.getByLabelText<HTMLSelectElement>(tb.from).value).toBe("1");
    fireEvent.click(screen.getByTestId("beats-cut"));
    await settle();
    expect(calls).toEqual([["cut", { choice: { track: "music", every: 2, offset: 1 }, mode: "shorten" }]]);
    expect(toasts()).toMatchObject([{ tone: "success", text: tb.cuts(3) }]);
    fireEvent.change(screen.getByLabelText(tb.every), { target: { value: "1" } });
    expect(screen.queryByLabelText(tb.from)).toBeNull();
  });

  it("tells about clips that are too short and about nothing to cut", async () => {
    show(song([beat(0), beat(0.5)]));
    cut = () => ({ cuts: 1, tooShort: 2 });
    fireEvent.click(screen.getByTestId("beats-cut"));
    await settle();
    cut = () => {
      // eslint-disable-next-line @typescript-eslint/only-throw-error -- an IpcError is a plain object
      throw { kind: "invalidEdit", message: "nothing to edit" };
    };
    fireEvent.click(screen.getByTestId("beats-cut"));
    await settle();
    expect(toasts()).toMatchObject([
      { tone: "info", text: tb.cuts(1), detail: tb.tooShort(2) },
      { tone: "info", text: tb.nothingToCut },
    ]);
  });

  it("only splits when the music is linked to the main track", async () => {
    const main = track("main", "video", [clip("film", { visual: visual(), link: "l" })]);
    show(song([beat(0), beat(0.5)], "l"), main);
    expect(screen.getByLabelText<HTMLSelectElement>(tb.mode).value).toBe("split");
    fireEvent.click(screen.getByTestId("beats-cut"));
    await settle();
    expect(calls).toMatchObject([["cut", { mode: "split" }]]);
  });

  it("scrolls into view once when the clip menu asks for it", () => {
    const scroll = vi.fn();
    Element.prototype.scrollIntoView = scroll;
    useUiStore.getState().setBeatsRequested(true);
    show(song([]));
    expect(scroll).toHaveBeenCalledOnce();
    expect(useUiStore.getState().beatsRequested).toBe(false);
  });
});

describe("beats of a clip and a track", () => {
  it("reads the tempo off the usual distance", () => {
    expect(tempoOf(clipBeats({ markers: [beat(0), beat(0.5), beat(1), beat(2)] }))).toBe(120);
    expect(tempoOf([S])).toBeNull();
  });

  it("cannot shorten clips to music on the main track", () => {
    const main = track("main", "video", [clip("film", { markers: [beat(1)] })]);
    expect(canShorten({ tracks: [main], mainTrack: "main" }, main)).toBe(false);
    expect(canShorten({ tracks: [main, song([])], mainTrack: "main" }, song([]))).toBe(true);
  });
});
