import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  type ClipView_Serialize,
  type CutoutSubject_Serialize,
  type EffectInfo_Serialize,
  events,
  type IpcError,
  mockCommands,
  type MockCommandHandlers,
} from "@/bindings";
import { armEyedropper, disarmEyedropper, eyedropperStore } from "@/features/compositing/eyedropper";
import { applyEffect } from "@/features/effects/effectActions";
import { clip, MEDIA, projectState, S, track, visual } from "@/features/inspector/testProject";
import { useLibraryStore } from "@/features/library/libraryStore";
import { formatBytes } from "@/features/preferences/preferences";
import { armTracking, useTrackingStore } from "@/features/tracking/objectTracking";
import { t } from "@/i18n";
import { jobResults } from "@/ipc/jobResults";
import { useAppStore } from "@/stores/appStore";
import { playheadStore, setPlayhead } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { clearSelection, setSelection } from "@/stores/selectionStore";
import { useToastStore } from "@/stores/toastStore";

import {
  answerCutoutConsent,
  cancelCutout,
  cutOutObject,
  paintCutout,
  prepareCutouts,
  prepareForEffect,
  setBackgroundRemoval,
  setCutoutSubject,
  startCutoutSync,
} from "./cutoutActions";
import { CutoutConsentDialog } from "./CutoutConsentDialog";
import { applyCutoutStates, armBrush, setBrushStroke, useCutoutStore } from "./cutoutStore";

const tc = t.inspector.cutout;
let calls: [string, unknown][];
let downloaded: { people: boolean; object: boolean };

const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));
const toasts = () => useToastStore.getState().toasts;
const store = () => useCutoutStore.getState();
const named = (name: string) => calls.filter(([command]) => command === name).map(([, args]) => args);
const finish = async (kind?: IpcError["kind"]) => {
  jobResults.finished({ jobId: "job-1", result: kind ? { Err: { kind, message: "" } } : { Ok: null } });
  await settle();
};
/** Tauri rejects a failed command with the serialized `IpcError` itself, not an `Error`. */
const refuse = (kind: IpcError["kind"]) => () => {
  // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- see above
  return Promise.reject({ kind, message: "" });
};

const removal = (enabled: boolean): ClipView_Serialize["effects"][number] => ({
  id: "fx",
  effect: { id: "cutout", version: 1 },
  enabled,
  mix: { value: 1 },
  params: {},
  lut: null,
  region: null,
  missing: false,
});
const objectSubject = (marks = 0): CutoutSubject_Serialize => ({
  kind: "object",
  region: "r1",
  marks: Array.from({ length: marks }, () => ({ at: { x: 0.5, y: 0.5 }, keep: true })),
});

function project(...clips: ClipView_Serialize[]) {
  useProjectStore.setState({ state: projectState([track("main", "video", clips)]) });
}

function mock(handlers: Partial<MockCommandHandlers> = {}) {
  const record =
    (name: string, result: unknown = null) =>
    (args: unknown) => (calls.push([name, args]), result as never);
  mockCommands({
    listCutoutModels: () => [
      { model: "people", bytes: "26000000", downloaded: downloaded.people, partialBytes: null },
      { model: "object", bytes: "150000000", downloaded: downloaded.object, partialBytes: null },
    ],
    startCutout: record("start", "job-1"),
    cancelJob: record("cancel"),
    addEffect: record("addEffect"),
    setEffectEnabled: record("setEffectEnabled"),
    setCutoutSubject: record("setCutoutSubject"),
    addCutoutMarks: record("addCutoutMarks"),
    getCutoutStates: () => ({ revision: 0, faces: [], clips: [] }),
    listJobs: () => ({ revision: 0, jobs: [] }),
    ...handlers,
  });
}

beforeEach(() => {
  calls = [];
  downloaded = { people: true, object: true };
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  mock();
  project(clip("a", { visual: visual() }), clip("b", { start: 2 * S, visual: visual() }));
});

afterEach(() => {
  vi.restoreAllMocks();
  useCutoutStore.setState(useCutoutStore.getInitialState(), true);
  useTrackingStore.setState(useTrackingStore.getInitialState(), true);
  disarmEyedropper();
  clearSelection();
  setPlayhead(0);
  useProjectStore.setState({ state: null });
  useLibraryStore.setState({ effects: null, status: "idle" });
  useAppStore.setState({ previewOccluders: 0 });
});

describe("cutout states", () => {
  it("drops states that are older than the ones shown", () => {
    applyCutoutStates({ revision: 3, faces: [], clips: [{ clip: "a", state: { kind: "preparing" } }] });
    applyCutoutStates({ revision: 2, faces: [], clips: [] });
    expect(store().states.get("a")).toEqual({ kind: "preparing" });
    applyCutoutStates({
      revision: 4,
      faces: [],
      clips: [{ clip: "a", state: { kind: "ready", gaps: false } }],
    });
    expect(store().states.get("a")).toEqual({ kind: "ready", gaps: false });
  });
});

describe("turning the background removal on", () => {
  it("adds it first in the stack of every clip and starts the job", async () => {
    await setBackgroundRemoval(["a", "b"], true);
    expect(calls).toEqual([
      ["addEffect", { clips: ["a", "b"], effect: "cutout", settings: null, index: 0 }],
      ["start", { clips: ["a", "b"], allowDownload: false }],
    ]);
    expect(store().job).toMatchObject({ id: "job-1", cancelling: false });
    await finish();
    expect(store().job).toBeNull();
    expect(toasts()).toMatchObject([{ tone: "success", text: tc.done }]);
  });

  it("switches an existing one on and off, and prepares nothing when it goes off", async () => {
    project(clip("a", { visual: visual(), effects: [removal(true)] }));
    await setBackgroundRemoval(["a"], false);
    project(clip("a", { visual: visual(), effects: [removal(false)] }));
    expect(named("start")).toEqual([]);
    await setBackgroundRemoval(["a"], true);
    const refs = [{ clip: "a", effect: "fx" }];
    expect(calls).toEqual([
      ["setEffectEnabled", { refs, enabled: false }],
      ["setEffectEnabled", { refs, enabled: true }],
      ["start", { clips: ["a"], allowDownload: false }],
    ]);
  });

  it("does not start the job when the edit was refused", async () => {
    mock({ addEffect: refuse("trackLocked") });
    await setBackgroundRemoval(["a"], true);
    expect(named("start")).toEqual([]);
    expect(toasts()).toHaveLength(1);
  });
});

describe("the download question", () => {
  beforeEach(() => {
    downloaded = { people: false, object: false };
    render(<CutoutConsentDialog />);
  });

  it("asks with the size of the model the clip needs and starts after a yes", async () => {
    await act(() => setBackgroundRemoval(["a"], true));
    expect(named("start")).toEqual([]);
    const dialog = screen.getByTestId("cutout-consent");
    expect(dialog.textContent).toContain(tc.consentTitle);
    expect(dialog.textContent).toContain(formatBytes("26000000"));
    expect(dialog.textContent).toContain(tc.duration);
    expect(useAppStore.getState().previewOccluders).toBe(1);
    fireEvent.click(screen.getByTestId("cutout-consent-start"));
    await settle();
    expect(named("start")).toEqual([{ clips: ["a"], allowDownload: true }]);
    expect(store().job?.stage).toBe("downloadingModel");
    expect(screen.queryByTestId("cutout-consent")).toBeNull();
  });

  it("leaves the effect on after a no and asks again next time", async () => {
    await act(() => setBackgroundRemoval(["a"], true));
    fireEvent.click(screen.getByTestId("cutout-consent-cancel"));
    await settle();
    expect(calls.map(([name]) => name)).toEqual(["addEffect"]);
    expect(store()).toMatchObject({ consent: null, job: null });
    expect(toasts()).toEqual([]);
    await act(() => prepareCutouts(["a"]));
    expect(screen.getByTestId("cutout-consent")).toBeTruthy();
  });

  it("asks for both models when a clip is inside a compound clip", async () => {
    applyCutoutStates({
      revision: 1,
      faces: [],
      clips: [
        { clip: "inner", state: { kind: "missing", outdated: false } },
        { clip: "a", state: { kind: "ready", gaps: false } },
      ],
    });
    await act(() => prepareCutouts([]));
    expect(store().consent).toEqual({ clips: [], bytes: "176000000" });
  });

  it("asks for the object model although the project mirror still says people", async () => {
    downloaded = { people: true, object: false };
    await act(() => cutOutObject("a", "r1"));
    expect(store().consent).toEqual({ clips: ["a"], bytes: "150000000" });
  });
});

describe("the job", () => {
  it("is one at a time, also for a quick second click", async () => {
    await Promise.all([prepareCutouts(["a"]), prepareCutouts(["a"])]);
    expect(named("start")).toHaveLength(1);
    await prepareCutouts(["b"]);
    expect(named("start")).toHaveLength(1);
    expect(toasts()).toMatchObject([{ tone: "info", text: tc.busy }]);
  });

  it("explains a busy or an impossible start", async () => {
    mock({ startCutout: refuse("busy") });
    await prepareCutouts(["a"]);
    mock({ startCutout: refuse("unavailable") });
    await prepareCutouts(["a"]);
    expect(toasts()).toMatchObject([
      { tone: "info", text: tc.busy },
      { tone: "error", text: tc.failed, detail: tc.unavailable },
    ]);
    expect(store().job).toBeNull();
  });

  it("can be started again after the network failed", async () => {
    await prepareCutouts(["a"]);
    await finish("network");
    expect(toasts()).toMatchObject([{ tone: "error", text: tc.failed, detail: t.errors.kinds.network }]);
    await prepareCutouts(["a"]);
    expect(named("start")).toHaveLength(2);
  });

  it("is cancelled without a toast", async () => {
    await prepareCutouts(["a"]);
    cancelCutout();
    cancelCutout();
    await settle();
    expect(named("cancel")).toEqual([{ id: "job-1" }]);
    expect(store().job?.cancelling).toBe(true);
    await finish("cancelled");
    expect(store().job).toBeNull();
    expect(toasts()).toEqual([]);
  });

  it("does not start for an offline clip", async () => {
    const state = projectState([track("main", "video", [clip("a", { visual: visual() })])]);
    state.project.media = MEDIA.map((m) => (m.id === "v" ? { ...m, status: "offline" } : m));
    useProjectStore.setState({ state });
    await prepareCutouts(["a"]);
    expect(named("start")).toEqual([]);
    expect(toasts()).toMatchObject([{ text: tc.failed, detail: tc.offline }]);
  });
});

describe("the subject", () => {
  it("starts the job only when an effect of the clip uses the cutout", async () => {
    await setCutoutSubject("a", { kind: "object", region: "r1" });
    expect(calls.map(([name]) => name)).toEqual(["setCutoutSubject"]);
    applyCutoutStates({
      revision: 1,
      faces: [],
      clips: [{ clip: "a", state: { kind: "ready", gaps: false } }],
    });
    await setCutoutSubject("a", { kind: "people" });
    expect(named("setCutoutSubject").at(-1)).toEqual({
      clip: "a",
      subject: { kind: "people" },
      removeBackground: false,
    });
    expect(named("start")).toEqual([{ clips: ["a"], allowDownload: false }]);
  });

  it("cuts out a tracked object in one step", async () => {
    await cutOutObject("a", "r1");
    expect(calls).toEqual([
      ["setCutoutSubject", { clip: "a", subject: { kind: "object", region: "r1" }, removeBackground: true }],
      ["start", { clips: ["a"], allowDownload: false }],
    ]);
  });

  it("switches a removal that is off on again in the same step", async () => {
    project(clip("a", { visual: visual({ cutout: objectSubject() }), effects: [removal(false)] }));
    await cutOutObject("a", "r1");
    expect(calls.map(([name]) => name)).toEqual(["setCutoutSubject", "start"]);
  });
});

describe("effects that read a cutout", () => {
  const info = (id: string, matte: boolean) => ({ id, matte }) as EffectInfo_Serialize;

  beforeEach(() =>
    useLibraryStore.setState({ effects: [info("person-outline", true), info("blur", false)] }),
  );

  it("start preparing when they are added, others do not", async () => {
    await applyEffect(["a"], "blur");
    await settle();
    expect(named("start")).toEqual([]);
    await applyEffect(["a"], "person-outline");
    await settle();
    expect(named("start")).toEqual([{ clips: ["a"], allowDownload: false }]);
  });

  it("do not on a clip without a picture from a file, or when adding failed", async () => {
    project(clip("card", { visual: visual(), source: { kind: "color", color: "#ff0000ff" } }));
    prepareForEffect(["card"]);
    mock({ addEffect: refuse("trackLocked") });
    await applyEffect(["card"], "person-outline");
    await settle();
    expect(calls).toEqual([]);
  });
});

describe("the brush", () => {
  const line = [
    { x: 0.2, y: 0.5 },
    { x: 0.25, y: 0.5 },
  ];

  beforeEach(() => {
    project(clip("a", { visual: visual({ cutout: objectSubject(29) }), effects: [removal(true)] }));
    setSelection(["a"]);
  });

  it("adds a stroke on the frame it was painted on, and stays on", async () => {
    armBrush("a", false);
    await paintCutout("a", S, line);
    expect(named("addCutoutMarks")).toMatchObject([{ clip: "a", at: S, keep: false }]);
    expect((named("addCutoutMarks")[0] as { points: unknown[] }).points).toHaveLength(3);
    expect(store().brush).toEqual({ clip: "a", keep: false });
    // Nothing starts by itself: "Update cutout" does.
    expect(named("start")).toEqual([]);
  });

  it("says when there is no room for more marks, and why a stroke was refused", async () => {
    armBrush("a", true);
    await paintCutout("a", S, [
      { x: 0.1, y: 0.5 },
      { x: 0.9, y: 0.5 },
    ]);
    expect(named("addCutoutMarks")).toEqual([]);
    mock({ addCutoutMarks: refuse("invalidEdit") });
    await paintCutout("a", S, line);
    expect(toasts()).toMatchObject([
      { text: tc.tooManyMarks },
      { text: tc.markRefused, detail: tc.markRefusedWhy },
    ]);
  });

  it("ignores a stroke of a clip that is not painted any more", async () => {
    await paintCutout("a", S, line);
    armBrush("b", true);
    await paintCutout("a", S, line);
    expect(calls).toEqual([]);
  });

  describe("goes away", () => {
    let stop: () => void;
    beforeEach(async () => {
      stop = startCutoutSync();
      await settle();
      armBrush("a", true);
      setBrushStroke(line);
    });
    afterEach(() => stop());

    it("when another clip is selected", () => {
      setSelection(["b"]);
      expect(store()).toMatchObject({ brush: null, stroke: [] });
    });

    it("when playback starts", () => {
      playheadStore.setState({ state: "playing" });
      expect(store().brush).toBeNull();
      playheadStore.setState({ state: "paused" });
    });

    it("when an undo takes the object away, not on another edit", () => {
      project(clip("a", { visual: visual({ cutout: objectSubject() }) }));
      expect(store().brush).not.toBeNull();
      project(clip("a", { visual: visual() }));
      expect(store().brush).toBeNull();
    });

    it("when another draw mode is turned on, and turns those off itself", () => {
      armTracking("a");
      expect(store().brush).toBeNull();
      armBrush("a", true);
      expect(useTrackingStore.getState().drawing).toBeNull();
      armEyedropper(["a"]);
      expect(store().brush).toBeNull();
      armBrush("a", true);
      expect(eyedropperStore.getState().clips).toBeNull();
    });
  });
});

describe("startCutoutSync", () => {
  it("takes the states, follows their changes and a job from before a reload", async () => {
    mock({
      getCutoutStates: () => ({
        revision: 1,
        faces: [],
        clips: [{ clip: "a", state: { kind: "preparing" } }],
      }),
      listJobs: () => ({
        revision: 1,
        jobs: [
          {
            id: "job-1",
            kind: "cutout",
            stage: "cuttingOut",
            state: "running",
            progress: 0.2,
            subject: null,
          },
        ],
      }),
    });
    const stop = startCutoutSync();
    await vi.waitFor(() => expect(store().job).toMatchObject({ id: "job-1", progress: 0.2 }));
    await events.jobProgress.emit({ jobId: "job-1", stage: "cuttingOut", progress: 0.5 });
    await events.jobProgress.emit({ jobId: "other", stage: "makingProxy", progress: 0.9 });
    await vi.waitFor(() => expect(store().job?.progress).toBe(0.5));
    await events.cutoutStatesChanged.emit({
      revision: 2,
      faces: [],
      clips: [{ clip: "a", state: { kind: "ready", gaps: true } }],
    });
    await vi.waitFor(() => expect(store().states.get("a")).toEqual({ kind: "ready", gaps: true }));
    await finish();
    expect(store().job).toBeNull();
    stop();
  });
});

it("a no without an open question does nothing", async () => {
  await answerCutoutConsent(true);
  expect(calls).toEqual([]);
});
