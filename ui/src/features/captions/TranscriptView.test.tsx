import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { mockCommands, type SpeechTrack } from "@/bindings";
import { clip, projectState, S, track, visual } from "@/features/inspector/testProject";
import { t } from "@/i18n";
import { playheadStore } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";

import { CaptionsPanel } from "./CaptionsPanel";
import { useCaptionStore } from "./captionStore";
import { karaokeCaption } from "./testCaptions";

const tt = t.captions.transcript;
let calls: [string, unknown][];
let speechTracks: SpeechTrack[];

const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));
const sent = (name: string) => calls.filter(([command]) => command === name).map(([, args]) => args);

const caption = (...args: Parameters<typeof karaokeCaption>) =>
  clip(args[0], {
    ...karaokeCaption(...args),
    duration: 2 * S,
    audio: null,
    visual: visual(),
    sourceDuration: null,
  });

const LINES = [
  caption("a", 0, [["To", 0, S / 2], " ", ["jest", S / 2, S], " ", ["zdanie.", S, 2 * S]]),
  caption("b", 2 * S, [["Yyy,", 0, S], " ", ["drugie.", S, 2 * S]]),
];

function project(captions = LINES, revision = 1, locked = false) {
  return projectState(
    [track("main", "video", [clip("v1")]), track("cap", "caption", captions, locked)],
    revision,
  );
}

async function show(captions = LINES, locked = false) {
  useProjectStore.setState({ state: project(captions, 1, locked) });
  render(<CaptionsPanel />);
  await settle();
}

const word = (name: string) => screen.getByRole("option", { name });
const selected = () =>
  screen
    .getAllByRole("option")
    .filter((each) => each.getAttribute("aria-selected") === "true")
    .map((each) => each.textContent);
const press = (key: string, more = {}) => fireEvent.keyDown(screen.getByRole("listbox"), { key, ...more });

beforeEach(() => {
  calls = [];
  speechTracks = [{ track: "main", forcesMain: true, isDefault: true }];
  vi.stubGlobal("requestAnimationFrame", (run: () => void) => setTimeout(run, 0));
  vi.stubGlobal("cancelAnimationFrame", (id: number) => clearTimeout(id));
  mockCommands({
    getSpeechTracks: () => speechTracks,
    cutWords: (args) => (calls.push(["cutWords", args]), null),
    seek: (args) => (calls.push(["seek", args]), 1),
  });
  useCaptionStore.setState({ mode: "transcript" });
});

afterEach(() => {
  useProjectStore.setState({ state: null });
  useCaptionStore.setState({
    mode: "lines",
    track: null,
    speechTrack: null,
    cutMain: true,
    dialogOpen: false,
  });
  playheadStore.setState({ state: "paused", time: 0, rate: 0 });
  vi.unstubAllGlobals();
});

describe("TranscriptView (F3.10)", () => {
  it("seeks to a clicked word and selects it", async () => {
    await show();
    fireEvent.pointerDown(word("drugie."), { button: 0 });
    await settle();
    expect(selected()).toEqual(["drugie."]);
    expect(sent("seek")).toEqual([{ time: 3 * S, mode: "exact" }]);
  });

  it("cuts a run selected with Shift+click over a line break", async () => {
    await show();
    fireEvent.pointerDown(word("zdanie."), { button: 0 });
    fireEvent.pointerDown(word("Yyy,"), { button: 0, shiftKey: true });
    expect(selected()).toEqual(["zdanie.", "Yyy,"]);
    press("Delete");
    await settle();
    expect(sent("cutWords")).toEqual([
      {
        words: [
          { clip: "a", index: 2 },
          { clip: "b", index: 0 },
        ],
        speechTrack: "main",
        cutMain: true,
        fillers: false,
      },
    ]);
    expect(selected()).toEqual([]);
  });

  it("selects by dragging, and stops when the button is up", async () => {
    await show();
    fireEvent.pointerDown(word("To"), { button: 0 });
    fireEvent.pointerMove(word("jest"), { buttons: 1 });
    expect(selected()).toEqual(["To", "jest"]);
    fireEvent.pointerMove(word("zdanie."), { buttons: 0 });
    expect(selected()).toEqual(["To", "jest"]);
  });

  it("extends with Shift+arrows, clears with Escape and cuts with Backspace", async () => {
    await show();
    fireEvent.pointerDown(word("jest"), { button: 0 });
    press("ArrowRight", { shiftKey: true });
    expect(selected()).toEqual(["jest", "zdanie."]);
    press("ArrowLeft", { shiftKey: true });
    press("ArrowLeft", { shiftKey: true });
    expect(selected()).toEqual(["To", "jest"]);
    press("Escape");
    expect(selected()).toEqual([]);
    press("Backspace");
    await settle();
    expect(sent("cutWords")).toEqual([]);
  });

  it("drops the selection when the words change, not on another edit", async () => {
    await show();
    fireEvent.pointerDown(word("jest"), { button: 0 });
    act(() => useProjectStore.setState({ state: project(LINES, 2) }));
    expect(selected()).toEqual(["jest"]);
    act(() => useProjectStore.setState({ state: project(LINES.slice(1), 3) }));
    expect(selected()).toEqual([]);
  });

  it("marks the spoken word while playing only", async () => {
    await show();
    act(() => playheadStore.setState({ time: S / 2 }));
    expect(word("jest").className).not.toContain("underline");
    act(() => playheadStore.setState({ state: "playing", rate: 1 }));
    expect(word("jest").className).toContain("underline");
    expect(word("To").className).not.toContain("underline");
  });

  it("asks whether to cut the picture only for speech that is not tied to it", async () => {
    speechTracks = [
      { track: "main", forcesMain: true, isDefault: true },
      { track: "cap", forcesMain: false, isDefault: false },
    ];
    await show();
    const picture = () => screen.getByLabelText<HTMLInputElement>(t.captions.scope.cutPicture);
    expect(picture().checked && picture().disabled).toBe(true);
    fireEvent.change(screen.getByLabelText(t.captions.scope.track), { target: { value: "cap" } });
    fireEvent.click(picture());
    fireEvent.pointerDown(word("To"), { button: 0 });
    fireEvent.click(screen.getByRole("button", { name: tt.cutCount(1) }));
    await settle();
    expect(sent("cutWords")).toMatchObject([{ speechTrack: "cap", cutMain: false }]);
  });

  it("cannot cut on a locked caption track or without speech", async () => {
    speechTracks = [];
    await show(LINES, true);
    expect(screen.getByText(t.captions.scope.none)).toBeTruthy();
    fireEvent.pointerDown(word("To"), { button: 0 });
    press("Delete");
    await settle();
    expect(sent("cutWords")).toEqual([]);
  });

  it("offers a transcription when the captions have no word timings", async () => {
    await show([caption("a", 0, ["Bez czasów"])]);
    expect(screen.getByText(tt.noTimings)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: tt.transcribe }));
    expect(useCaptionStore.getState()).toMatchObject({ dialogOpen: true, keepFillers: true });
  });
});
