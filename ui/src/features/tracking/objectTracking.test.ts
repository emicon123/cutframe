import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { mockCommands, type ObjectTrackingReport } from "@/bindings";
import { clip, media, projectState, S, track, visual } from "@/features/inspector/testProject";
import { t } from "@/i18n";
import { pl } from "@/i18n/pl";
import { setPlayhead } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { useToastStore } from "@/stores/toastStore";

import {
  armTracking,
  canTrackObjects,
  drawingTarget,
  finishTracking,
  regionTarget,
  rememberTrackingReport,
  startTracking,
  trackDisabledReason,
  type TrackingJob,
  trackingProgress,
  trackingToast,
  useTrackingStore,
} from "./objectTracking";
import { regionLabel } from "./regionName";

const tt = t.inspector.tracking;
const JOB: TrackingJob = { id: "job-1", clip: "c", progress: null, cancelling: false };
const BOX = { center: { x: 0.5, y: 0.5 }, size: { x: 0.2, y: 0.1 } };

const item = (overrides: { locked?: boolean; kind?: "video" | "image"; offline?: boolean } = {}) => {
  const file = media("v", overrides.kind ?? "video");
  if (overrides.offline) file.status = "offline";
  return {
    clip: clip("c", { visual: visual() }),
    track: track("t", "video", [], overrides.locked),
    media: file,
  };
};

const report = (overrides: Partial<ObjectTrackingReport> = {}): ObjectTrackingReport => ({
  jobId: "job-1",
  clip: "c",
  region: "r1",
  coveredStart: 0,
  coveredEnd: 2 * S,
  partial: false,
  failure: null,
  ...overrides,
});

const toasts = () =>
  useToastStore.getState().toasts.map(({ tone, text, detail }) => ({ tone, text, detail }));
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  useToastStore.setState({ toasts: [] });
});

afterEach(() => {
  useTrackingStore.setState({ drawing: null, draft: null, job: null, selected: null });
  useProjectStore.setState({ state: null });
  setPlayhead(0);
  vi.unstubAllGlobals();
});

describe("availability", () => {
  it("tracks only video file clips", () => {
    expect(canTrackObjects(item())).toBe(true);
    expect(canTrackObjects(item({ kind: "image" }))).toBe(false);
  });

  it("says why Track object is disabled", () => {
    expect(trackDisabledReason(item(), null, true)).toBeNull();
    expect(trackDisabledReason(item(), JOB, true)).toBe(tt.running);
    expect(trackDisabledReason(item({ locked: true }), null, true)).toBe(t.errors.kinds.trackLocked);
    expect(trackDisabledReason(item({ offline: true }), null, true)).toBe(t.inspector.faceBlur.offline);
    expect(trackDisabledReason(item(), null, false)).toBe(tt.outside);
  });
});

describe("regionTarget", () => {
  const tracks = [track("main", "video", [clip("c", { visual: visual(), trackedRegions: ["r1"] })])];

  it("sends the armed clip with the box being drawn", () => {
    const state = { drawing: { clip: "c" }, draft: BOX, selected: null };
    expect(regionTarget(state, tracks, [])).toEqual({ clip: "c", draft: BOX, tracked: null });
  });

  it("sends the selected row while its clip is selected and still lists it", () => {
    const state = { drawing: null, draft: null, selected: { clip: "c", region: "r1" } };
    expect(regionTarget(state, tracks, ["c"])).toEqual({ clip: "c", draft: null, tracked: "r1" });
    expect(regionTarget(state, tracks, ["other"])).toBeNull();
    expect(regionTarget({ ...state, selected: { clip: "c", region: "gone" } }, tracks, ["c"])).toBeNull();
  });
});

describe("drawingTarget", () => {
  it("gives the armed clip with its source aspect", () => {
    useProjectStore.setState({
      state: projectState([track("main", "video", [clip("c", { visual: visual() })])]),
    });
    expect(drawingTarget()).toBeNull();
    armTracking("c");
    expect(drawingTarget()).toEqual({ clip: "c", aspect: 1920 / 1080 });
  });
});

describe("job", () => {
  it("starts at the playhead, leaves the draw mode and follows the progress", async () => {
    const sent: unknown[] = [];
    mockCommands({ startObjectTracking: (args) => (sent.push(args), "job-1") });
    setPlayhead(S / 2);
    armTracking("c");
    await startTracking("c", BOX);
    expect(sent).toEqual([{ request: { clip: "c", at: S / 2, center: BOX.center, size: BOX.size } }]);
    expect(useTrackingStore.getState()).toMatchObject({ drawing: null, draft: null, job: JOB });
    trackingProgress({ jobId: "other", stage: "trackingObject", progress: 0.9 } as never);
    trackingProgress({ jobId: "job-1", stage: "trackingObject", progress: 0.4 } as never);
    expect(useTrackingStore.getState().job?.progress).toBe(0.4);
  });

  it("turns an immediate failure into a toast", async () => {
    mockCommands({
      // Tauri rejects a failed command with the serialized `IpcError` itself, not an `Error`.
      // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- see above
      startObjectTracking: () => Promise.reject({ kind: "busy", message: "busy" }),
    });
    await startTracking("c", BOX);
    await settle();
    expect(useTrackingStore.getState().job).toBeNull();
    expect(toasts()).toEqual([{ tone: "error", text: tt.failed, detail: tt.running }]);
  });

  it("selects the new row and shows the report's toast at the end", () => {
    useTrackingStore.setState({ job: JOB });
    rememberTrackingReport(report());
    finishTracking("job-1", null);
    expect(useTrackingStore.getState()).toMatchObject({ job: null, selected: { clip: "c", region: "r1" } });
    expect(toasts()).toEqual([{ tone: "success", text: tt.done, detail: undefined }]);
  });

  it("ends silently after a cancel and with the error toast after a failure", () => {
    useTrackingStore.setState({ job: JOB });
    finishTracking("job-1", { kind: "cancelled", message: "" });
    expect(toasts()).toEqual([]);
    finishTracking("job-2", { kind: "io", message: "" });
    expect(toasts()[0]).toMatchObject({ tone: "error", text: tt.failed });
  });
});

describe("trackingToast", () => {
  it("names the covered part when the object was lost", () => {
    const toast = trackingToast(
      report({ partial: true, coveredStart: S + S / 5, coveredEnd: 4 * S + S / 2 }),
    );
    expect(toast).toEqual({ tone: "success", text: tt.partial("0:01.2", "0:04.5") });
    expect(toast.text).toContain("0:01.2 to 0:04.5");
  });

  it("explains why nothing was stored", () => {
    expect(trackingToast(report({ region: null, failure: "noDetail" })).text).toBe(tt.failures.noDetail);
    expect(trackingToast(report({ region: null, failure: "lostAtStart" })).text).toBe(
      tt.failures.lostAtStart,
    );
    expect(trackingToast(undefined).text).toBe(tt.notTracked);
  });
});

describe("names", () => {
  it("shows the stored name or the numbered default, in both languages", () => {
    const view = { kind: "object" as const, number: 3, name: null };
    expect(regionLabel(view)).toBe("Object 3");
    expect(regionLabel({ ...view, name: "  Ball " })).toBe("Ball");
    expect(regionLabel({ ...view, kind: "face" })).toBe("Face 3");
    expect(pl.inspector.tracking.defaultNames.object(3)).toBe("Obiekt 3");
    expect(pl.inspector.tracking.partial("0:01.2", "0:04.5")).toContain("od 0:01.2 do 0:04.5");
  });
});
