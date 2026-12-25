import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { type ClipView_Serialize, type MediaView_Serialize, mockCommands } from "@/bindings";
import {
  canAnalyse,
  finishFraming,
  framingProgress,
  framingToast,
  hasFraming,
  rememberFramingReport,
  useFramingStore,
  zoomPercent,
} from "@/features/framing/framingStore";
import { t } from "@/i18n";
import { jobResults } from "@/ipc/jobResults";
import { useToastStore } from "@/stores/toastStore";

import { FramingSection } from "./FramingSection";
import { clip, projectState, track, visual } from "./testProject";

const tf = t.inspector.framing;
const video = { id: "v", kind: "video", status: "online" } as unknown as MediaView_Serialize;
const film = (id: string, overrides: Partial<ClipView_Serialize> = {}) =>
  clip(id, { visual: visual(), ...overrides });
const item = (each: ClipView_Serialize, media: MediaView_Serialize | null = video, locked = false) => ({
  clip: each,
  track: { ...track("main", "video", [each]), locked },
  media,
});
const region = { id: "r1", media: "v", kind: "object", number: 1, name: "Rower" } as const;

let calls: unknown[];
const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));
const toasts = () => useToastStore.getState().toasts;

function show(...items: ReturnType<typeof item>[]) {
  const { project } = projectState(items.map((each) => each.track));
  const trackedRegions = [region] as unknown as typeof project.trackedRegions;
  return render(<FramingSection targets={items} project={{ ...project, trackedRegions }} />);
}

beforeEach(() => {
  calls = [];
  mockCommands({
    startSceneDetection: (args) => (calls.push(["scenes", args]), "scenes-1"),
    startStabilization: (args) => (calls.push(["stabilize", args]), "steady-1"),
    setStabilization: (args) => (calls.push(["set", args]), null),
    startAutoReframe: (args) => (calls.push(["reframe", args]), "reframe-1"),
    cancelJob: (args) => (calls.push(["cancel", args]), null),
  });
});

afterEach(() => {
  useFramingStore.setState(useFramingStore.getInitialState(), true);
  useToastStore.setState({ toasts: [] });
});

describe("FramingSection (F3.34, F3.40, F3.41)", () => {
  it("is for clips of video files, and for a freeze frame that kept a stabilisation", () => {
    const freeze = { kind: "freeze", media: "v", sourceTime: 0 } as const;
    expect(canAnalyse(item(film("a")))).toBe(true);
    expect(hasFraming(item(film("a"), { ...video, kind: "image" }))).toBe(false);
    expect(hasFraming(item(clip("a", { visual: null })))).toBe(false);
    expect(hasFraming(item(film("a", { source: freeze })))).toBe(false);
    const steady = visual({ stabilize: { level: "light", zoom: 1.05 } });
    expect(hasFraming(item(film("a", { source: freeze, visual: steady })))).toBe(true);
  });

  it("measures a clip first, shows the progress and cancels without a toast", async () => {
    show(item(film("a")));
    expect(screen.getByTestId("stabilize-off")).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(screen.getByRole("button", { name: tf.stabilize.levels.medium }));
    await settle();
    expect(calls).toEqual([["stabilize", { clip: "a", level: "medium" }]]);
    act(() => framingProgress({ jobId: "steady-1", stage: "analyzingMotion", progress: 0.25 }));
    expect(screen.getByTestId("stabilize-progress").getAttribute("aria-valuenow")).toBe("25");
    fireEvent.click(screen.getByTestId("stabilize-progress-cancel"));
    await settle();
    expect(calls.at(-1)).toEqual(["cancel", { id: "steady-1" }]);
    jobResults.finished({ jobId: "steady-1", result: { Err: { kind: "cancelled", message: "" } } });
    await settle();
    expect(screen.getByTestId("stabilize-medium")).toBeEnabled();
    expect(toasts()).toEqual([]);
  });

  it("changes the level of a measured clip and turns it off without a job", async () => {
    const steady = visual({ stabilize: { level: "medium", zoom: 1.12 } });
    show(item(film("a", { visual: steady, motionCovered: true })));
    expect(screen.getByTestId("stabilize-medium")).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByTestId("stabilize-hint").textContent).toBe(tf.stabilize.enlarged(12));
    fireEvent.click(screen.getByTestId("stabilize-medium"));
    fireEvent.click(screen.getByTestId("stabilize-strong"));
    fireEvent.click(screen.getByTestId("stabilize-off"));
    await settle();
    expect(calls).toEqual([
      ["set", { clip: "a", level: "strong" }],
      ["set", { clip: "a", level: null }],
    ]);
  });

  it("offers to measure a clip that was made longer", async () => {
    const steady = visual({ stabilize: { level: "strong", zoom: 1.2 } });
    show(item(film("a", { visual: steady })));
    expect(screen.getByTestId("stabilize-hint").textContent).toBe(tf.stabilize.outdated);
    fireEvent.click(screen.getByTestId("stabilize-again"));
    await settle();
    expect(calls).toEqual([["stabilize", { clip: "a", level: "strong" }]]);
  });

  it("reframes one clip around a tracked object, several around their faces", async () => {
    const { unmount } = show(item(film("a", { trackedRegions: ["r1"] })));
    fireEvent.change(screen.getByLabelText(tf.reframe.subject), { target: { value: "r1" } });
    fireEvent.click(screen.getByTestId("reframe-button"));
    await settle();
    expect(calls).toEqual([["reframe", { request: { clips: ["a"], region: "r1" } }]]);
    act(() => finishFraming("reframe", "reframe-1", { kind: "cancelled", message: "" }));
    unmount();
    show(item(film("a", { trackedRegions: ["r1"] })), item(film("b")));
    expect(screen.queryByTestId("reframe-subject")).toBeNull();
    expect(screen.queryByTestId("scene-cuts-button")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: tf.reframe.button(2) }));
    await settle();
    expect(calls.at(-1)).toEqual(["reframe", { request: { clips: ["a", "b"], region: null } }]);
  });

  it("cannot start while a job of the kind runs elsewhere, on a locked track or offline", () => {
    const job = { id: "x", clips: ["other"], progress: null, cancelling: false };
    useFramingStore.setState({ sceneCuts: job });
    const { unmount } = show(item(film("a")));
    expect(screen.getByTestId("scene-cuts-button")).toBeDisabled();
    expect(screen.getByTestId("scene-cuts-hint").textContent).toBe(tf.running);
    expect(screen.getByTestId("reframe-button")).toBeEnabled();
    unmount();
    const locked = show(item(film("a"), video, true));
    expect(screen.getByTestId("reframe-hint").textContent).toBe(t.errors.kinds.trackLocked);
    expect(screen.getByTestId("stabilize-light")).toBeDisabled();
    locked.unmount();
    show(item(film("a"), { ...video, status: "offline" }));
    expect(screen.getByTestId("reframe-button")).toBeDisabled();
  });

  it("splits at scene cuts and says how many there are", async () => {
    show(item(film("a")));
    fireEvent.click(screen.getByTestId("scene-cuts-button"));
    await settle();
    expect(calls).toEqual([["scenes", { clip: "a" }]]);
    rememberFramingReport({ kind: "sceneCuts", report: { jobId: "scenes-1", clip: "a", cuts: 3 } });
    jobResults.finished({ jobId: "scenes-1", result: { Ok: null } });
    await settle();
    expect(toasts()).toMatchObject([{ tone: "success", text: tf.scenes.found(3) }]);
  });

  it("tells what each job did", () => {
    const reframe = (reframed: string[], withoutSubject: string[], unchanged: string[]) =>
      framingToast({ kind: "reframe", report: { jobId: "j", reframed, withoutSubject, unchanged } });
    expect(framingToast({ kind: "sceneCuts", report: { jobId: "j", clip: "a", cuts: 0 } }).text).toBe(
      tf.scenes.none,
    );
    const steady = (zoom: number) =>
      framingToast({ kind: "stabilize", report: { jobId: "j", clip: "a", zoom } });
    expect(steady(1.081)).toMatchObject({ text: tf.stabilize.done, detail: tf.stabilize.enlarged(9) });
    expect(steady(1).text).toBe(tf.stabilize.steady);
    expect(reframe(["a", "b"], ["b"], [])).toMatchObject({
      tone: "info",
      text: tf.reframe.done(2),
      detail: tf.reframe.centred(1),
    });
    expect(reframe(["a"], [], ["b"])).toMatchObject({ tone: "success" });
    expect(reframe([], [], ["a"]).text).toBe(tf.reframe.unchanged);
    expect([zoomPercent(null), zoomPercent(1.08)]).toEqual([0, 8]);
    finishFraming("reframe", "gone", { kind: "stale", message: "" });
    expect(toasts()).toMatchObject([{ text: tf.reframe.failed, detail: tf.clipChanged }]);
  });
});
