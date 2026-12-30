import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  type AddHighlightsRequest,
  type Highlight_Serialize,
  type HighlightList_Serialize,
  type HighlightSettings,
  mockCommands,
} from "@/bindings";
import { useExportStore } from "@/features/export/exportStore";
import { clip, projectState, S, track, visual } from "@/features/inspector/testProject";
import { t } from "@/i18n";
import { jobResults } from "@/ipc/jobResults";
import { useProjectStore } from "@/stores/projectStore";
import { setSelection } from "@/stores/selectionStore";
import { clearRange, timelineViewStore } from "@/stores/timelineViewStore";
import { useToastStore } from "@/stores/toastStore";

import { AutoPanel } from "./AutoPanel";
import {
  forgetHighlights,
  highlightProgress,
  rememberHighlightsAdded,
  useHighlightStore,
} from "./highlightStore";
import { fail, settle, stubBrowser } from "./testAuto";

const th = t.auto.highlights;
const initial = useHighlightStore.getInitialState();
let calls: [string, unknown][];
let find: (settings: HighlightSettings) => HighlightList_Serialize;
let start: () => string;
const sent = (name: string) => calls.filter(([command]) => command === name).map(([, args]) => args);

const highlight = (from: number, to: number, text: string | null = null): Highlight_Serialize => ({
  range: { start: from * S, end: to * S },
  picture: from * S,
  reasons: ["speech", "face"],
  text,
});
const BEST = highlight(40, 70, "Best of all");
const LAST = highlight(100, 125);
const FOUND = [BEST, highlight(5, 30), LAST];
const list = (highlights: Highlight_Serialize[]): HighlightList_Serialize => ({
  highlights,
  hasSound: true,
  hasTranscript: false,
});

const video = (id: string, at: number, length: number) =>
  clip(id, { start: at * S, duration: length * S, visual: visual() });
const show = (revision: number, extra: ReturnType<typeof video>[] = []) =>
  act(() =>
    useProjectStore.setState({
      state: projectState([track("main", "video", [video("v", 10, 200), ...extra])], revision),
    }),
  );
const end = async (jobId: string, error?: "cancelled" | "io") => {
  jobResults.finished({
    jobId,
    result: error ? { Err: { kind: error, message: "" } } : { Ok: null },
  });
  await settle();
};

/** The panel with the finished analysis of clip `v`. */
async function review() {
  show(1);
  setSelection(["v"]);
  render(<AutoPanel />);
  fireEvent.click(screen.getByTestId("highlights-find"));
  await settle();
  await end("job-1");
}

const rows = () => screen.getAllByTestId("highlight-row");
const box = (seconds: string) => screen.getByLabelText<HTMLInputElement>(th.choose(seconds));

beforeEach(() => {
  calls = [];
  find = () => list(FOUND);
  let job = 0;
  start = () => `job-${(job += 1)}`;
  stubBrowser();
  mockCommands({
    startHighlightAnalysis: (args) => (calls.push(["analyse", args]), start()),
    findHighlights: ({ settings }) => (calls.push(["find", settings]), find(settings)),
    startAddingHighlights: ({ request }) => (calls.push(["add", request]), start()),
    cancelJob: (args) => (calls.push(["cancelJob", args]), null),
    seek: (args) => (calls.push(["seek", args]), 1),
  });
});

afterEach(() => {
  useProjectStore.setState({ state: null });
  useHighlightStore.setState(initial, true);
  useExportStore.setState(useExportStore.getInitialState(), true);
  setSelection([]);
  clearRange();
  vi.unstubAllGlobals();
});

describe("HighlightsView (F4.12)", () => {
  it("asks for a video clip, then analyses the selected one and lists what was found", async () => {
    show(1);
    render(<AutoPanel />);
    expect(screen.getByText(th.intro)).toBeTruthy();
    expect(screen.queryByTestId("highlights-find")).toBeNull();
    act(() => setSelection(["v"]));
    fireEvent.click(screen.getByTestId("highlights-find"));
    await settle();
    expect(sent("analyse")).toEqual([{ clip: "v" }]);
    await end("job-1");
    expect(sent("find")).toContainEqual({ maxLength: 30 * S, count: 5 });
    expect(rows()).toHaveLength(3);
    // Times are timeline times: the clip starts at 10 s.
    expect(rows()[0]?.textContent).toContain("0:50.0");
    expect(rows()[0]?.textContent).toContain("Best of all");
    expect(rows()[0]?.textContent).toContain(`${th.reasons.speech}, ${th.reasons.face}`);
    expect(screen.getByText(th.noTranscript)).toBeTruthy();
    expect(screen.getByTestId("highlights-add").textContent).toBe(th.add(3));
  });

  it("shows the progress and cancels without a toast", async () => {
    show(1);
    setSelection(["v"]);
    render(<AutoPanel />);
    fireEvent.click(screen.getByTestId("highlights-find"));
    await settle();
    act(() => highlightProgress({ jobId: "job-1", stage: "ratingMoments", progress: 0.4 }));
    expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe("40");
    fireEvent.click(screen.getByTestId("highlights-progress-cancel"));
    await settle();
    expect(sent("cancelJob")).toEqual([{ id: "job-1" }]);
    await end("job-1", "cancelled");
    expect(screen.getByTestId("highlights-find")).toBeTruthy();
    expect(useToastStore.getState().toasts).toEqual([]);
  });

  it("says why an analysis cannot start in words that fit", async () => {
    start = () => fail("unavailable");
    show(1);
    setSelection(["v"]);
    render(<AutoPanel />);
    fireEvent.click(screen.getByTestId("highlights-find"));
    await settle();
    expect(useToastStore.getState().toasts).toMatchObject([
      { tone: "error", text: th.failed, detail: t.auto.errors.unavailable },
    ]);
  });

  it("asks again when a setting changes and says when nothing is good enough", async () => {
    await review();
    find = () => list([]);
    fireEvent.change(screen.getByTestId("highlights-length"), { target: { value: "60" } });
    fireEvent.change(screen.getByTestId("highlights-count"), { target: { value: "8" } });
    await settle();
    expect(sent("find").at(-1)).toEqual({ maxLength: 60 * S, count: 8 });
    expect(screen.getByText(th.empty)).toBeTruthy();
    expect(screen.getByTestId("highlights-add")).toBeDisabled();
  });

  it("adds only the checked fragments and then offers to export each", async () => {
    await review();
    fireEvent.click(box("0:15.0"));
    fireEvent.click(screen.getByTestId("highlights-add"));
    await settle();
    // A second click while it runs adds nothing.
    fireEvent.click(screen.getByTestId("highlights-add"));
    expect(sent("add")).toEqual([
      {
        clip: "v",
        ranges: [BEST.range, LAST.range],
        name: th.clipName,
        vertical: false,
      } satisfies Partial<AddHighlightsRequest>,
    ]);
    rememberHighlightsAdded({ jobId: "job-2", clips: ["h1", "h2"], withoutSubject: [] });
    await end("job-2");
    show(2, [video("h1", 210, 30), video("h2", 240, 25)]);
    await settle();
    expect(screen.getByTestId("highlights-added").textContent).toBe(t.auto.added);
    expect(screen.getAllByTestId("highlight-export")).toHaveLength(2);
    // The unchecked one stays unchecked, the added ones cannot be added twice.
    expect(screen.getByTestId("highlights-add")).toBeDisabled();
    expect(box("0:50.0")).toBeDisabled();

    for (const button of screen.getAllByTestId("highlight-export")) fireEvent.click(button);
    await settle();
    expect(timelineViewStore.getState().range).toEqual({ in: 240 * S, out: 265 * S });
    expect(useExportStore.getState().dialogOpen).toBe(true);
  });

  it("offers the fragments again after an undo", async () => {
    await review();
    fireEvent.click(screen.getByTestId("highlights-add"));
    await settle();
    rememberHighlightsAdded({ jobId: "job-2", clips: ["h1", "h2", "h3"], withoutSubject: [] });
    await end("job-2");
    show(2, [video("h1", 210, 30), video("h2", 240, 25), video("h3", 265, 25)]);
    expect(screen.getByTestId("highlights-add")).toBeDisabled();
    show(3);
    await settle();
    expect(screen.queryByTestId("highlight-export")).toBeNull();
    expect(screen.queryByTestId("highlights-added")).toBeNull();
    expect(screen.getByTestId("highlights-add").textContent).toBe(th.add(3));
  });

  it("adds in 9:16 with its own progress and says where nobody was found", async () => {
    await review();
    expect(screen.queryByTestId("highlights-vertical-hint")).toBeNull();
    fireEvent.click(screen.getByTestId("highlights-vertical"));
    expect(screen.getByText(th.verticalHint)).toBeTruthy();
    fireEvent.click(screen.getByTestId("highlights-add"));
    await settle();
    expect(sent("add")).toMatchObject([{ vertical: true }]);
    act(() => highlightProgress({ jobId: "job-2", stage: "findingSubject", progress: 0.5 }));
    expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe("50");
    rememberHighlightsAdded({ jobId: "job-2", clips: ["h1", "h2", "h3"], withoutSubject: ["h2"] });
    await end("job-2");
    show(2, [video("h1", 210, 30), video("h2", 240, 25), video("h3", 265, 25)]);
    expect(screen.getByText(th.centred(1))).toBeTruthy();
  });

  it("greys the list out when the clip changed, until an undo or a new analysis", async () => {
    await review();
    find = () => fail("stale");
    show(2);
    await settle();
    expect(screen.getByRole("status").textContent).toBe(t.auto.stale);
    expect(screen.queryByTestId("highlights-add")).toBeNull();
    expect(screen.getByTestId("highlights-list")).toHaveAttribute("inert");
    find = () => list(FOUND);
    show(3);
    await settle();
    expect(screen.getByTestId("highlights-add")).toBeEnabled();
    find = () => fail("stale");
    show(4);
    await settle();
    fireEvent.click(screen.getByTestId("highlights-again"));
    await settle();
    expect(sent("analyse")).toHaveLength(2);
  });

  it("keeps the review while another clip is selected and offers to analyse that one", async () => {
    await review();
    show(2, [video("w", 210, 60)]);
    act(() => setSelection(["w"]));
    expect(rows()).toHaveLength(3);
    fireEvent.click(screen.getByTestId("highlights-find-selected"));
    await settle();
    expect(sent("analyse").at(-1)).toEqual({ clip: "w" });
  });

  it("goes to a clicked fragment, and forgets everything with the project", async () => {
    await review();
    fireEvent.click(screen.getByText("0:50.0"));
    await settle();
    expect(sent("seek")).toEqual([{ time: 50 * S, mode: "exact" }]);
    act(() => forgetHighlights());
    expect(screen.queryByTestId("highlight-row")).toBeNull();
  });
});
