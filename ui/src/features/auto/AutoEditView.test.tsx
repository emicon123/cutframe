import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  type AutoEditPlan_Serialize,
  type AutoEditSettings_Deserialize,
  type AutoEditSegment,
  mockCommands,
} from "@/bindings";
import { clip, media, MEDIA, projectState, S, track } from "@/features/inspector/testProject";
import { t } from "@/i18n";
import { jobResults } from "@/ipc/jobResults";
import { type ProjectState, useProjectStore } from "@/stores/projectStore";
import { useToastStore } from "@/stores/toastStore";
import { useUiStore } from "@/stores/uiStore";

import { autoEditProgress, chooseAutoEditMedia, useAutoEditStore } from "./autoEditStore";
import { AutoPanel } from "./AutoPanel";
import { fail, settle, stubBrowser } from "./testAuto";

const te = t.auto.edit;
const initial = useAutoEditStore.getInitialState();
let calls: [string, unknown][];
let plan: (settings: AutoEditSettings_Deserialize) => AutoEditPlan_Serialize;
let create: () => null;
let project: ProjectState;
const sent = (name: string) => calls.filter(([command]) => command === name).map(([, args]) => args);

const segment = (id: string, sample: number, at: number): AutoEditSegment => ({
  moment: { media: id, sample: sample * S },
  sourceIn: sample * S,
  start: at * S,
  duration: 2 * S,
});
const PLAN: AutoEditPlan_Serialize = {
  segments: [segment("v", 3, 0), segment("img", 0, 2), segment("v", 7, 4)],
  duration: 6 * S,
  bpm: 120,
  endsEarly: false,
  unused: [],
};

const show = (revision: number, clips: string[] = [], items = MEDIA) => {
  const state = projectState(
    [
      track(
        "main",
        "video",
        clips.map((id) => clip(id)),
      ),
    ],
    revision,
  );
  project = { ...state, project: { ...state.project, media: items } };
  act(() => useProjectStore.setState({ state: project }));
};
const end = async (jobId: string) => {
  jobResults.finished({ jobId, result: { Ok: null } });
  await settle();
};

/** The panel with the plan for a video and a photo. */
async function review() {
  show(1);
  chooseAutoEditMedia(MEDIA, ["v", "a", "img"]);
  render(<AutoPanel />);
  fireEvent.click(screen.getByTestId("auto-edit-prepare"));
  await settle();
  await end("job-1");
}

beforeEach(() => {
  calls = [];
  plan = () => PLAN;
  create = () => null;
  let job = 0;
  stubBrowser();
  mockCommands({
    startAutoEditAnalysis: (args) => (calls.push(["analyse", args]), `job-${(job += 1)}`),
    planAutoEdit: ({ settings }) => (calls.push(["plan", settings]), plan(settings)),
    createAutoEdit: ({ settings }) => (calls.push(["create", settings]), create()),
    getProject: () => project,
    cancelJob: (args) => (calls.push(["cancelJob", args]), null),
    setPlaybackTarget: (args) => (calls.push(["target", args]), 1),
    seek: (args) => (calls.push(["seek", args]), 2),
    togglePlayback: () => (calls.push(["toggle", null]), null),
  });
  useUiStore.setState({ autoMode: "edit" });
});

afterEach(() => {
  useProjectStore.setState({ state: null });
  useAutoEditStore.setState(initial, true);
  useUiStore.setState({ autoMode: "highlights" });
  vi.unstubAllGlobals();
});

describe("AutoEditView (F4.13)", () => {
  it("explains itself until media are chosen, and asks for a song", () => {
    const silent = [media("v", "video")];
    show(1, [], silent);
    render(<AutoPanel />);
    expect(screen.getByText(te.intro)).toBeTruthy();
    act(() => chooseAutoEditMedia(silent, ["v"]));
    expect(screen.getByText(te.noMusic)).toBeTruthy();
    expect(screen.getByTestId("auto-edit-prepare")).toBeDisabled();
  });

  it("takes a song of the selection as the music and lists the planned segments", async () => {
    const items = [...MEDIA, media("b", "audio")];
    show(1, [], items);
    chooseAutoEditMedia(items, ["v", "img", "b"]);
    render(<AutoPanel />);
    expect(screen.getAllByTestId("auto-edit-media")).toHaveLength(2);
    fireEvent.click(screen.getByTestId("auto-edit-prepare"));
    await settle();
    expect(sent("analyse")).toEqual([{ media: ["v", "img"], music: "b" }]);
    act(() => autoEditProgress({ jobId: "job-1", stage: "ratingMoments", progress: 0.25 }));
    expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe("25");
    await end("job-1");
    expect(sent("plan")).toContainEqual({ pace: "medium", length: 30 * S, keepSound: false, excluded: [] });
    expect(screen.getAllByTestId("auto-edit-segment")).toHaveLength(3);
  });

  it("creates exactly the reviewed edit, once, and again after an undo", async () => {
    await review();
    fireEvent.change(screen.getByTestId("auto-edit-pace"), { target: { value: "fast" } });
    fireEvent.change(screen.getByTestId("auto-edit-length"), { target: { value: "song" } });
    fireEvent.click(screen.getByTestId("auto-edit-keep-sound"));
    // The plan on screen is not the one for these settings yet.
    expect(screen.getByTestId("auto-edit-create")).toBeDisabled();
    await settle();
    const reviewed = sent("plan").at(-1);
    expect(reviewed).toEqual({ pace: "fast", length: null, keepSound: true, excluded: [] });
    create = () => {
      const after = projectState([track("main", "video", [clip("n1"), clip("n2")])], 2);
      project = after;
      return null;
    };
    fireEvent.click(screen.getByTestId("auto-edit-create"));
    await settle();
    expect(sent("create")).toEqual([reviewed]);
    expect(screen.getByTestId("auto-edit-created").textContent).toBe(t.auto.added);
    expect(screen.queryByTestId("auto-edit-create")).toBeNull();
    show(3);
    await settle();
    expect(screen.getByTestId("auto-edit-create")).toBeEnabled();
  });

  it("replaces a moment by excluding it", async () => {
    await review();
    const buttons = screen.getAllByTestId("auto-edit-another");
    fireEvent.click(buttons[2] as HTMLElement);
    await settle();
    expect(sent("plan").at(-1)).toMatchObject({ excluded: [{ media: "v", sample: 7 * S }] });
  });

  it("says what is odd about the plan and what is left out", async () => {
    plan = () => ({
      ...PLAN,
      bpm: null,
      endsEarly: true,
      unused: [{ media: "tall", reason: "noRoom" }],
    });
    await review();
    expect(screen.getByText(te.noBeat)).toBeTruthy();
    expect(screen.getByText(te.endsEarly("0:06.0"))).toBeTruthy();
    expect(screen.getByTestId("auto-edit-unused").textContent).toBe(`tall.file${te.unused.noRoom}`);
  });

  it("cannot create an empty edit", async () => {
    plan = () => ({ ...PLAN, segments: [], duration: 0 });
    await review();
    expect(screen.getByText(te.empty)).toBeTruthy();
    expect(screen.getByTestId("auto-edit-create")).toBeDisabled();
  });

  it("offers to analyse again when a medium changed or another song is chosen", async () => {
    await review();
    plan = () => fail("stale");
    show(2);
    await settle();
    expect(screen.getByRole("status").textContent).toBe(t.auto.stale);
    plan = () => PLAN;
    fireEvent.click(screen.getByTestId("auto-edit-again"));
    await settle();
    await end("job-2");
    expect(screen.getByTestId("auto-edit-create")).toBeEnabled();
    show(3, [], [...MEDIA, media("b", "audio")]);
    fireEvent.change(screen.getByTestId("auto-edit-music"), { target: { value: "b" } });
    expect(screen.queryByTestId("auto-edit-create")).toBeNull();
    expect(screen.getByTestId("auto-edit-prepare")).toBeEnabled();
  });

  it("shows a failure as a toast and keeps the plan", async () => {
    await review();
    create = () => fail("trackLocked");
    fireEvent.click(screen.getByTestId("auto-edit-create"));
    await settle();
    expect(useToastStore.getState().toasts).toMatchObject([
      { tone: "error", text: te.createFailed, detail: t.errors.kinds.trackLocked },
    ]);
    expect(screen.getByTestId("auto-edit-create")).toBeEnabled();
  });

  it("plays a moment of a video in the source preview", async () => {
    await review();
    fireEvent.click(screen.getAllByTitle(te.play)[0] as HTMLElement);
    await settle();
    expect(sent("target")).toEqual([{ target: { kind: "media", media: "v" } }]);
    expect(sent("seek")).toEqual([{ time: 3 * S, mode: "exact" }]);
    expect(sent("toggle")).toHaveLength(1);
  });
});
