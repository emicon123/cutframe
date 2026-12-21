import { afterEach, describe, expect, it, vi } from "vitest";

import { type ExportReport, type JobFinished, type JobProgress, mockCommands } from "@/bindings";
import { t } from "@/i18n";
import { useToastStore } from "@/stores/toastStore";

import {
  cancelExport,
  type ExportAction,
  type ExportState,
  exportEnd,
  exportReducer,
  exportRunning,
  finishExport,
  initialExportState,
  startExportJob,
  stopExport,
  useExportStore,
} from "./exportStore";

const progress = (jobId: string, stage: JobProgress["stage"], value: number | null): JobProgress => ({
  jobId,
  stage,
  progress: value,
});

const finished = (jobId: string, err?: "cancelled" | "io"): JobFinished => ({
  jobId,
  result: err ? { Err: { kind: err, message: "m" } } : { Ok: null },
});

const done: ExportReport = {
  jobId: "x",
  outcome: { kind: "done", path: "D:\\V\\Trip.mp4", bytes: "1048576", encoder: "nvenc", elapsedMs: 1 },
};

const reduce = (...actions: Parameters<typeof exportReducer>[1][]): ExportState =>
  actions.reduce(exportReducer, initialExportState);

afterEach(() => {
  useExportStore.setState(initialExportState);
  vi.useRealTimers();
});

describe("exportReducer", () => {
  it("tracks the stages and samples only encoding progress", () => {
    const s = reduce(
      { type: "started", id: "x", still: false },
      { type: "progress", event: progress("x", "exportPreparing", null), now: 0 },
      { type: "progress", event: progress("x", "exportEncoding", 0.1), now: 500 },
      { type: "progress", event: progress("x", "exportEncoding", 0.2), now: 600 },
    );
    expect(s.job).toMatchObject({ id: "x", stage: "exportEncoding", progress: 0.2, encodingSince: 500 });
    expect(s.job?.samples).toHaveLength(2);
    const finalizing = exportReducer(s, {
      type: "progress",
      event: progress("x", "exportFinalizing", null),
      now: 700,
    });
    expect(finalizing.job).toMatchObject({ stage: "exportFinalizing", progress: null, encodingSince: 500 });
    expect(finalizing.job?.samples).toHaveLength(2);
  });

  it("adopts an export whose progress arrives before startExport resolved", () => {
    const s = reduce({ type: "progress", event: progress("x", "exportPreparing", null), now: 0 });
    expect(s.job?.id).toBe("x");
    expect(exportReducer(s, { type: "started", id: "x", still: false })).toBe(s);
  });

  it("ignores other jobs (imports, the encoder probe)", () => {
    const s = reduce(
      { type: "progress", event: progress("i", "probing", 0.5), now: 0 },
      { type: "progress", event: progress("p", "probingEncoders", null), now: 0 },
    );
    expect(s.job).toBeNull();
    expect(exportEnd(s, finished("p"))).toBeNull();
  });

  it("does not bring a finished export back", () => {
    const s = reduce({ type: "started", id: "x", still: false }, { type: "finished", id: "x" });
    expect(
      reduce(
        { type: "started", id: "x", still: false },
        { type: "finished", id: "x" },
        { type: "started", id: "x", still: false },
      ).job,
    ).toBeNull();
    expect(
      exportReducer(s, { type: "progress", event: progress("x", "exportEncoding", 1), now: 0 }).job,
    ).toBeNull();
  });

  it("never lets a late first answer undo the probe result", () => {
    const probed = { probed: true, encoders: [] };
    const s = reduce({ type: "capabilities", capabilities: probed });
    expect(exportReducer(s, { type: "capabilities", capabilities: { probed: false, encoders: [] } })).toBe(s);
  });
});

describe("exportEnd", () => {
  it("uses the report, also when the job id was never seen", () => {
    const s = reduce({ type: "report", event: done });
    expect(exportEnd(s, finished("x"))).toEqual({ kind: "report", outcome: done.outcome });
  });

  it("is cancelled without a report, and an error from jobFinished otherwise", () => {
    const s = reduce({ type: "started", id: "x", still: false });
    expect(exportEnd(s, finished("x", "cancelled"))).toEqual({ kind: "cancelled" });
    expect(exportEnd(s, finished("x", "io"))).toMatchObject({ kind: "error", error: { kind: "io" } });
  });
});

describe("finishExport", () => {
  it("clears the card and shows the done toast", () => {
    useExportStore.setState(
      reduce({ type: "started", id: "x", still: false }, { type: "report", event: done }),
    );
    finishExport(finished("x"));
    expect(useExportStore.getState().job).toBeNull();
    expect(useToastStore.getState().toasts).toMatchObject([
      { tone: "success", text: t.export.doneTitle("Trip.mp4"), detail: "1.0 MB" },
    ]);
  });

  it("shows nothing for a cancel or another job", () => {
    useExportStore.setState(reduce({ type: "started", id: "x", still: false }));
    finishExport(finished("other"));
    expect(useExportStore.getState().job?.id).toBe("x");
    finishExport(finished("x", "cancelled"));
    expect(useExportStore.getState().job).toBeNull();
    expect(useToastStore.getState().toasts).toEqual([]);
  });
});

describe("cancel", () => {
  it("asks Rust once and marks the card as cancelling", async () => {
    const ids: string[] = [];
    mockCommands({
      cancelJob: ({ id }) => {
        ids.push(id);
        return null;
      },
    });
    useExportStore.setState(reduce({ type: "started", id: "x", still: false }));
    await cancelExport();
    await cancelExport();
    expect(ids).toEqual(["x"]);
    expect(useExportStore.getState().job?.cancelling).toBe(true);
  });

  it("stopExport resolves when jobFinished arrives", async () => {
    mockCommands({
      cancelJob: () => {
        setTimeout(() => finishExport(finished("x", "cancelled")), 10);
        return null;
      },
    });
    useExportStore.setState(reduce({ type: "started", id: "x", still: false }));
    await stopExport();
    expect(useExportStore.getState().job).toBeNull();
  });

  it("stopExport gives up after the timeout", async () => {
    vi.useFakeTimers();
    mockCommands({ cancelJob: () => null });
    useExportStore.setState(reduce({ type: "started", id: "x", still: false }));
    const stopped = stopExport(2000);
    await vi.advanceTimersByTimeAsync(2000);
    await expect(stopped).resolves.toBeUndefined();
    expect(useExportStore.getState().job?.id).toBe("x");
  });

  it("stopExport does nothing without an export", async () => {
    mockCommands({});
    await expect(stopExport()).resolves.toBeUndefined();
  });
});

describe("stills", () => {
  const still: ExportReport = {
    jobId: "s",
    outcome: { kind: "done", path: "D:\\V\\Trip.png", bytes: "2048", encoder: null, elapsedMs: 1 },
  };
  const video = (): ExportState =>
    reduce(
      { type: "started", id: "x", still: false },
      { type: "progress", event: progress("x", "exportEncoding", 0.5), now: 0 },
    );

  it("routes a still beside a running video by job id", () => {
    const actions: ExportAction[] = [
      { type: "stillStarting" },
      // Progress before startExport resolved: not the card's export.
      { type: "progress", event: progress("s", "exportPreparing", null), now: 1 },
      { type: "started", id: "s", still: true },
      { type: "progress", event: progress("s", "exportEncoding", 1), now: 2 },
      { type: "report", event: still },
    ];
    const s = actions.reduce(exportReducer, video());
    expect(s.job).toMatchObject({ id: "x", stage: "exportEncoding", progress: 0.5 });
    expect(s.stills).toEqual(["s"]);
    expect(exportEnd(s, finished("s"))).toEqual({ kind: "report", outcome: still.outcome });

    const after = exportReducer(s, { type: "finished", id: "s" });
    expect(after.job).toBe(s.job);
    expect(after.stills).toEqual([]);
    expect(after.reports).toEqual([]);
    expect(after.done).toBeNull();
  });

  it("does not show a still on the card while it starts with no other export", () => {
    const s = reduce(
      { type: "stillStarting" },
      { type: "progress", event: progress("s", "exportPreparing", null), now: 0 },
    );
    expect(s.job).toBeNull();
    const started = exportReducer(s, { type: "started", id: "s", still: true });
    expect(started).toMatchObject({ job: null, stills: ["s"], pendingStills: 0 });
  });

  it("keeps the video's report when a still's report arrives in between", () => {
    const s = reduce(
      { type: "started", id: "x", still: false },
      { type: "started", id: "s", still: true },
      { type: "report", event: done },
      { type: "report", event: still },
    );
    expect(exportEnd(s, finished("x"))).toEqual({ kind: "report", outcome: done.outcome });
    expect(exportEnd(s, finished("s"))).toEqual({ kind: "report", outcome: still.outcome });
  });

  it("toasts a still that finished before startExport resolved, without touching the card", () => {
    const actions: ExportAction[] = [{ type: "stillStarting" }, { type: "report", event: still }];
    useExportStore.setState(actions.reduce(exportReducer, video()));
    finishExport(finished("s"));
    expect(useExportStore.getState().job?.id).toBe("x");
    expect(useExportStore.getState().done).toBeNull();
    expect(useToastStore.getState().toasts).toMatchObject([
      {
        tone: "success",
        text: t.export.doneTitle("Trip.png"),
        action: { kind: "exportedFile", path: "D:\\V\\Trip.png" },
      },
    ]);
    useExportStore.getState().dispatch({ type: "started", id: "s", still: true });
    expect(useExportStore.getState()).toMatchObject({ stills: [], pendingStills: 0 });
  });

  it("never counts for the quit guard", async () => {
    const cancelled: string[] = [];
    mockCommands({
      cancelJob: ({ id }) => {
        cancelled.push(id);
        return null;
      },
    });
    useExportStore.setState(reduce({ type: "started", id: "s", still: true }));
    expect(exportRunning()).toBe(false);
    await stopExport();
    expect(cancelled).toEqual([]);
  });
});

describe("startExportJob", () => {
  it("makes a video the card's job and a still only a routed id", async () => {
    let next = "x";
    mockCommands({ startExport: () => next });
    await startExportJob({ path: "D:\\V\\Trip", target: { kind: "audio", format: "mp3" } }, false);
    expect(useExportStore.getState().job?.id).toBe("x");
    next = "s";
    await startExportJob({ path: "D:\\V\\Trip", target: { kind: "still", format: "png", time: 0 } }, false);
    expect(useExportStore.getState()).toMatchObject({ job: { id: "x" }, stills: ["s"], pendingStills: 0 });
  });

  it("forgets a still start that failed", async () => {
    mockCommands({
      // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- Tauri rejects with the IpcError
      startExport: () => Promise.reject({ kind: "unavailable", message: "no GPU" }),
    });
    await expect(
      startExportJob({ path: "D:\\V\\Trip", target: { kind: "still", format: "jpeg", time: 0 } }, false),
    ).rejects.toMatchObject({ kind: "unavailable" });
    expect(useExportStore.getState()).toMatchObject({ stills: [], pendingStills: 0 });
  });
});

describe("done card", () => {
  it("shows the file of a finished video or audio export until dismissed or the next export", () => {
    const s = reduce(
      { type: "started", id: "x", still: false },
      { type: "report", event: done },
      { type: "finished", id: "x" },
    );
    expect(s.done).toEqual({ id: "x", path: "D:\\V\\Trip.mp4", loudness: null });
    expect(exportReducer(s, { type: "dismissDone" }).done).toBeNull();
    expect(exportReducer(s, { type: "started", id: "y", still: false }).done).toBeNull();
    expect(exportReducer(s, { type: "started", id: "s", still: true }).done).toEqual(s.done);
  });

  it("shows nothing after a failed or cancelled export", () => {
    const failed: ExportReport = {
      jobId: "x",
      outcome: { kind: "failed", error: "diskFull", media: null, keptPath: null, detail: "" },
    };
    expect(
      reduce(
        { type: "started", id: "x", still: false },
        { type: "report", event: failed },
        { type: "finished", id: "x" },
      ).done,
    ).toBeNull();
    expect(reduce({ type: "started", id: "x", still: false }, { type: "finished", id: "x" }).done).toBeNull();
  });
});
