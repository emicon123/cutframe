import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type JobId, mockCommands, type SilenceSettings, type TimeRange } from "@/bindings";
import { clip, projectState, S, track } from "@/features/inspector/testProject";
import { t } from "@/i18n";
import { jobResults } from "@/ipc/jobResults";
import { cutPreviewStore } from "@/stores/cutPreviewStore";
import { useProjectStore } from "@/stores/projectStore";
import { useToastStore } from "@/stores/toastStore";

import { CaptionsPanel } from "./CaptionsPanel";
import { useCaptionStore } from "./captionStore";
import {
  changeSettings,
  forgetSilences,
  rememberSilenceReport,
  silenceProgress,
  useSilenceStore,
} from "./silenceStore";

const ts = t.captions.silences;
const initial = useSilenceStore.getInitialState();
let calls: [string, unknown][];
let detect: (settings: SilenceSettings) => TimeRange[] | Promise<TimeRange[]>;

// Long enough for a few timer steps in a row: one takes up to 16 ms on Windows.
const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 60)));
const sent = (name: string) => calls.filter(([command]) => command === name).map(([, args]) => args);
const range = (start: number, end: number): TimeRange => ({ start: start * S, end: end * S });
const PAUSES = [range(2, 3), range(5, 7), range(9, 9.5)];

const fail = (kind: "stale" | "trackLocked" | "invalidEdit"): never => {
  // Rust's IpcError arrives as a plain object, not an Error.
  // eslint-disable-next-line @typescript-eslint/only-throw-error
  throw { kind, message: kind };
};

const edit = (revision: number) =>
  act(() =>
    useProjectStore.setState({ state: projectState([track("main", "video", [clip("v")])], revision) }),
  );

/** The panel after an analysis that suggested -40 dB. */
async function review(job: JobId = "job-1") {
  edit(1);
  render(<CaptionsPanel />);
  await settle();
  fireEvent.click(screen.getByRole("button", { name: ts.analyse }));
  await settle();
  await finish(job);
}

async function finish(job: JobId) {
  rememberSilenceReport({ jobId: job, track: "main", suggestedThresholdDb: -40 });
  jobResults.finished({ jobId: job, result: { Ok: null } });
  await settle();
}

const checkbox = (time: string) => screen.getByLabelText<HTMLInputElement>(ts.pauseAt(time));

beforeEach(() => {
  calls = [];
  detect = () => PAUSES;
  let job = 0;
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  vi.stubGlobal("requestAnimationFrame", (run: () => void) => setTimeout(run, 0));
  vi.stubGlobal("cancelAnimationFrame", (id: number) => clearTimeout(id));
  mockCommands({
    getSpeechTracks: () => [{ track: "main", forcesMain: true, isDefault: true }],
    startSilenceAnalysis: (args) => (calls.push(["start", args]), `job-${(job += 1)}`),
    detectSilences: ({ settings }) => (calls.push(["detect", settings]), detect(settings)),
    removeSilences: (args) => (calls.push(["remove", args]), null),
    cancelJob: (args) => (calls.push(["cancelJob", args]), null),
    seek: (args) => (calls.push(["seek", args]), 1),
  });
  useCaptionStore.setState({ mode: "silences" });
});

afterEach(() => {
  useProjectStore.setState({ state: null });
  useCaptionStore.setState({ mode: "lines" });
  useSilenceStore.setState(initial, true);
  vi.unstubAllGlobals();
});

describe("SilencesView (F3.12)", () => {
  it("analyses the speech track, then asks for pauses with the suggested threshold", async () => {
    await review();
    expect(sent("start")).toEqual([{ track: "main" }]);
    expect(sent("detect")[0]).toEqual({ thresholdDb: -40, minSilence: S / 2, padding: S / 10 });
    expect(screen.getAllByTestId("silences-row")).toHaveLength(3);
    expect(screen.getByRole("button", { name: ts.remove(3, "0:03.5") })).toBeTruthy();
    expect(cutPreviewStore.getState().ranges).toEqual(PAUSES);
  });

  it("shows the progress and cancels", async () => {
    edit(1);
    render(<CaptionsPanel />);
    await settle();
    fireEvent.click(screen.getByRole("button", { name: ts.analyse }));
    await settle();
    act(() => silenceProgress({ jobId: "job-1", stage: "analysingSpeech", progress: 0.4 }));
    expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe("40");
    fireEvent.click(screen.getByTestId("silences-progress-cancel"));
    await settle();
    expect(sent("cancelJob")).toEqual([{ id: "job-1" }]);
    jobResults.finished({ jobId: "job-1", result: { Err: { kind: "cancelled", message: "" } } });
    await settle();
    expect(screen.getByRole("button", { name: ts.analyse })).toBeTruthy();
    expect(useToastStore.getState().toasts).toEqual([]);
  });

  it("removes only the checked pauses, all in one command", async () => {
    await review();
    fireEvent.click(checkbox("0:05.0"));
    expect(cutPreviewStore.getState().ranges).toEqual([PAUSES[0], PAUSES[2]]);
    fireEvent.click(screen.getByRole("button", { name: ts.remove(2, "0:01.5") }));
    detect = () => fail("stale");
    edit(2);
    await settle();
    expect(sent("remove")).toEqual([{ ranges: [PAUSES[0], PAUSES[2]], cutMain: true }]);
    expect(screen.getByRole("status").textContent).toBe(ts.removed(2));
    expect(cutPreviewStore.getState().ranges).toEqual([]);
    // Undo: the analysis fits again, and the pause kept before is still unchecked.
    detect = () => PAUSES;
    edit(3);
    await settle();
    expect(screen.getAllByTestId("silences-row")).toHaveLength(3);
    expect(checkbox("0:05.0").checked).toBe(false);
  });

  it("keeps a pause unchecked when a setting moves its edges", async () => {
    await review();
    fireEvent.click(checkbox("0:05.0"));
    detect = () => [range(2, 3), range(4.9, 7.1)];
    act(() => changeSettings({ thresholdDb: -35 }));
    await settle();
    expect(checkbox("0:04.9").checked).toBe(false);
    expect(checkbox("0:02.0").checked).toBe(true);
    fireEvent.click(checkbox("0:04.9"));
    expect(checkbox("0:04.9").checked).toBe(true);
  });

  it("checks and unchecks all", async () => {
    await review();
    fireEvent.click(screen.getByTestId("silences-all"));
    expect(screen.getByTestId("silences-remove")).toBeDisabled();
    fireEvent.click(screen.getByTestId("silences-all"));
    expect(screen.getByTestId("silences-remove")).toBeEnabled();
  });

  it("asks once per frame and ends on the answer for the last setting", async () => {
    await review();
    calls = [];
    const answers: ((ranges: TimeRange[]) => void)[] = [];
    detect = () => new Promise((resolve) => answers.push(resolve));
    act(() => changeSettings({ thresholdDb: -50 }));
    act(() => changeSettings({ thresholdDb: -51 }));
    await settle();
    act(() => changeSettings({ thresholdDb: -52 }));
    act(() => changeSettings({ thresholdDb: -53 }));
    await settle();
    expect(sent("detect")).toMatchObject([{ thresholdDb: -51 }]);
    answers[0]?.([range(1, 2)]);
    await settle();
    answers[1]?.([range(3, 4)]);
    await settle();
    expect(sent("detect")).toMatchObject([{ thresholdDb: -51 }, { thresholdDb: -53 }]);
    expect(useSilenceStore.getState().ranges).toEqual([range(3, 4)]);
  });

  it("ignores an answer that comes after the project was replaced", async () => {
    await review();
    let answer: (ranges: TimeRange[]) => void = () => {};
    detect = () => new Promise((resolve) => (answer = resolve));
    act(() => changeSettings({ minSilence: S }));
    await settle();
    act(() => forgetSilences());
    answer(PAUSES);
    await settle();
    expect(useSilenceStore.getState().ranges).toBeNull();
  });

  it("says when the sound was edited and offers to analyse again", async () => {
    await review();
    detect = () => fail("stale");
    edit(2);
    await settle();
    expect(screen.getByRole("status").textContent).toBe(ts.stale);
    expect(screen.queryByTestId("silences-remove")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: ts.analyseAgain }));
    await settle();
    detect = () => PAUSES;
    await finish("job-2");
    expect(sent("start")).toHaveLength(2);
    expect(screen.getByTestId("silences-remove")).toBeEnabled();
  });

  it("seeks one second before a clicked pause", async () => {
    await review();
    fireEvent.click(screen.getByRole("button", { name: /0:05\.0/ }));
    await settle();
    expect(sent("seek")).toEqual([{ time: 4 * S, mode: "exact" }]);
  });

  it("says when nothing was found, and takes a typed length", async () => {
    detect = () => [];
    await review();
    expect(screen.getByText(ts.nothing)).toBeTruthy();
    const field = screen.getByTestId("silences-minimum");
    fireEvent.change(field, { target: { value: "20" } });
    fireEvent.blur(field);
    await settle();
    // Kept inside Rust's limits.
    expect(sent("detect").at(-1)).toMatchObject({ minSilence: S / 10 });
  });
});
