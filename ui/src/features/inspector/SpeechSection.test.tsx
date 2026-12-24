import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { mockCommands, type VoiceInfo } from "@/bindings";
import {
  finishReadAloud,
  rememberSpeechReport,
  sortVoices,
  speechProgress,
  useReadAloudStore,
} from "@/features/captions/readAloud";
import { textSource } from "@/features/text/testStyle";
import { t } from "@/i18n";
import { jobResults } from "@/ipc/jobResults";
import { setPlatform } from "@/lib/platform";
import { useToastStore } from "@/stores/toastStore";
import { useUiStore } from "@/stores/uiStore";

import type { InspectorItem } from "./sections";
import { SpeechSection } from "./SpeechSection";
import { clip, projectState, track, visual } from "./testProject";

const tr = t.inspector.readAloud;
const title = (id: string) =>
  clip(id, { source: textSource("Hello"), audio: null, visual: visual(), sourceDuration: null });
const titles = track("text", "text", [title("a"), title("b")]);
const targets: InspectorItem[] = titles.clips.map((each) => ({ clip: each, track: titles, media: null }));
const { project } = projectState([titles]);

let calls: unknown[];
let voices: VoiceInfo[];
const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));
const toasts = () => useToastStore.getState().toasts;

async function show(items = targets) {
  render(<SpeechSection targets={items} project={project} />);
  await settle();
}

beforeEach(() => {
  calls = [];
  voices = [
    { id: "paulina", name: "Paulina", language: "pl-PL" },
    { id: "zira", name: "Zira", language: "en-US" },
  ];
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  mockCommands({
    listVoices: () => voices,
    startTextToSpeech: (args) => (calls.push(args), "tts-1"),
    cancelJob: (args) => (calls.push(args), null),
  });
});

afterEach(() => {
  useReadAloudStore.setState(useReadAloudStore.getInitialState(), true);
  useToastStore.setState({ toasts: [] });
  useUiStore.setState({ readAloudRequested: false });
  setPlatform("other");
  vi.unstubAllGlobals();
});

describe("SpeechSection (F3.09)", () => {
  it("starts with a voice of the UI language and reads every selected text", async () => {
    await show();
    expect(screen.getByLabelText<HTMLSelectElement>(tr.voice).value).toBe("zira");
    const rate = screen.getByTestId("read-aloud-rate");
    fireEvent.change(rate, { target: { value: "9" } });
    fireEvent.blur(rate);
    fireEvent.click(screen.getByRole("button", { name: tr.create(2) }));
    await settle();
    expect(calls).toEqual([{ clips: ["a", "b"], voice: "zira", rate: 2 }]);
  });

  it("shows the progress, cancels, and says nothing after a cancel", async () => {
    await show();
    fireEvent.click(screen.getByTestId("read-aloud-create"));
    await settle();
    act(() => speechProgress({ jobId: "tts-1", stage: "synthesisingSpeech", progress: 0.5 }));
    expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe("50");
    fireEvent.click(screen.getByTestId("read-aloud-progress-cancel"));
    await settle();
    expect(calls.at(-1)).toEqual({ id: "tts-1" });
    jobResults.finished({ jobId: "tts-1", result: { Err: { kind: "cancelled", message: "" } } });
    await settle();
    expect(screen.getByTestId("read-aloud-create")).toBeEnabled();
    expect(toasts()).toEqual([]);
  });

  it("reports the clips added, the overlaps and the skipped texts", () => {
    rememberSpeechReport({ jobId: "x", clips: ["1", "2", "3"], skipped: 1, overlapping: 2 });
    finishReadAloud("x", null);
    expect(toasts()).toMatchObject([{ text: tr.added(3), detail: `${tr.overlapping(2)} ${tr.skipped(1)}` }]);
  });

  it("explains how to add a voice when none is installed, and looks again", async () => {
    const installed = voices;
    voices = [];
    await show();
    expect(screen.getByText(tr.noVoices)).toBeTruthy();
    expect(screen.getByText(tr.addVoiceWindows)).toBeTruthy();
    expect(screen.queryByTestId("read-aloud-create")).toBeNull();
    voices = installed;
    fireEvent.click(screen.getByRole("button", { name: tr.checkAgain }));
    await settle();
    expect(screen.getByTestId("read-aloud-create")).toBeEnabled();
  });

  it("names the macOS settings on a Mac", async () => {
    voices = [];
    setPlatform("mac");
    await show();
    expect(screen.getByText(tr.addVoiceMac)).toBeTruthy();
  });

  it("scrolls into view once when the clip menu asks for it", async () => {
    const scroll = vi.fn();
    Element.prototype.scrollIntoView = scroll;
    useUiStore.getState().setReadAloudRequested(true);
    await show();
    expect(scroll).toHaveBeenCalledOnce();
    expect(useUiStore.getState().readAloudRequested).toBe(false);
  });
});

describe("sortVoices", () => {
  it("puts the UI language first", () => {
    const de = { id: "h", name: "Hedda", language: "de-DE" };
    expect(sortVoices([...voices, de], "pl").map((voice) => voice.id)).toEqual(["paulina", "h", "zira"]);
  });
});
