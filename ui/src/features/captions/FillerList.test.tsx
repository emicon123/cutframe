import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type FillerMatch, mockCommands } from "@/bindings";
import { clip, projectState, S, track, visual } from "@/features/inspector/testProject";
import { t } from "@/i18n";
import { cutPreviewStore } from "@/stores/cutPreviewStore";
import { useProjectStore } from "@/stores/projectStore";

import { CaptionsPanel } from "./CaptionsPanel";
import { useCaptionStore } from "./captionStore";
import { karaokeCaption } from "./testCaptions";

const tf = t.captions.fillers;
let calls: [string, unknown][];
let matches: FillerMatch[];

const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 10)));
const sent = (name: string) => calls.filter(([command]) => command === name).map(([, args]) => args);

const line = clip("a", {
  ...karaokeCaption("a", 0, [
    ["Yyy,", 0, S],
    " ",
    ["to", S, 2 * S],
    " ",
    ["znaczy", 2 * S, 3 * S],
    " ",
    ["eee", 3 * S, 4 * S],
    " ",
    ["film.", 4 * S, 5 * S],
  ]),
  duration: 5 * S,
  audio: null,
  visual: visual(),
  sourceDuration: null,
});

const match = (tier: "sound" | "phrase", text: string, from: number, count = 1): FillerMatch => ({
  tier,
  text,
  words: Array.from({ length: count }, (_, i) => ({ clip: "a", index: from + i })),
  start: from * S,
  end: (from + count) * S,
});

const box = (text: string, time: string) => screen.getByLabelText<HTMLInputElement>(tf.cut(text, time));

async function open() {
  useProjectStore.setState({
    state: projectState([track("main", "video", [clip("v")]), track("cap", "caption", [line])]),
  });
  render(<CaptionsPanel />);
  await settle();
  fireEvent.click(screen.getByRole("button", { name: tf.open }));
  await settle();
}

beforeEach(() => {
  calls = [];
  matches = [match("sound", "Yyy,", 0), match("phrase", "to znaczy", 1, 2), match("sound", "eee", 3)];
  vi.stubGlobal("requestAnimationFrame", (run: () => void) => setTimeout(run, 0));
  vi.stubGlobal("cancelAnimationFrame", (id: number) => clearTimeout(id));
  mockCommands({
    getSpeechTracks: () => [{ track: "main", forcesMain: true, isDefault: true }],
    findFillerWords: (args) => (calls.push(["find", args]), matches),
    cutWords: (args) => (calls.push(["cutWords", args]), null),
    seek: (args) => (calls.push(["seek", args]), 1),
  });
  useCaptionStore.setState({ mode: "transcript", fillerLanguage: "pl" });
});

afterEach(() => {
  useProjectStore.setState({ state: null });
  useCaptionStore.setState({ mode: "lines", track: null, fillerLanguage: "en" });
  vi.unstubAllGlobals();
});

describe("FillerList (F3.11)", () => {
  it("checks the sounds and leaves the phrases to the user", async () => {
    await open();
    expect(sent("find")).toEqual([{ track: "cap", language: "pl" }]);
    expect(box("Yyy,", "0:00.0").checked).toBe(true);
    expect(box("eee", "0:03.0").checked).toBe(true);
    expect(box("to znaczy", "0:01.0").checked).toBe(false);
    expect(screen.getByText(tf.limit)).toBeTruthy();
    expect(screen.getByText(tf.phraseHint)).toBeTruthy();
    expect(cutPreviewStore.getState().ranges).toEqual([matches[0], matches[2]]);
  });

  it("cuts exactly the checked ones in one command", async () => {
    await open();
    fireEvent.click(box("Yyy,", "0:00.0"));
    fireEvent.click(box("to znaczy", "0:01.0"));
    fireEvent.click(screen.getByRole("button", { name: tf.remove(2) }));
    await settle();
    expect(sent("cutWords")).toEqual([
      {
        words: [
          { clip: "a", index: 1 },
          { clip: "a", index: 2 },
          { clip: "a", index: 3 },
        ],
        speechTrack: "main",
        cutMain: true,
        fillers: true,
      },
    ]);
  });

  it("switches a whole group", async () => {
    await open();
    fireEvent.click(screen.getByTestId("fillers-all-sound"));
    expect(screen.getByTestId("fillers-remove")).toBeDisabled();
    fireEvent.click(screen.getByTestId("fillers-all-phrase"));
    expect(screen.getByRole("button", { name: tf.remove(1) })).toBeEnabled();
  });

  it("drops matches that name other words by now", async () => {
    matches = [{ ...match("sound", "Yyy,", 0), words: [{ clip: "a", index: 4 }] }];
    await open();
    expect(screen.queryAllByTestId("fillers-row")).toEqual([]);
    expect(screen.getByTestId("fillers-remove")).toBeDisabled();
  });

  it("looks again in the other language, and says when there are none", async () => {
    await open();
    matches = [];
    fireEvent.change(screen.getByLabelText(tf.language), { target: { value: "en" } });
    await settle();
    expect(sent("find").at(-1)).toEqual({ track: "cap", language: "en" });
    expect(screen.getByText(tf.nothing)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: tf.back }));
    expect(screen.getByTestId("transcript-text")).toBeTruthy();
  });

  it("seeks to just before a clicked match", async () => {
    await open();
    fireEvent.click(screen.getByRole("button", { name: /0:03\.0/ }));
    await settle();
    expect(sent("seek")).toEqual([{ time: 2 * S, mode: "exact" }]);
  });
});
