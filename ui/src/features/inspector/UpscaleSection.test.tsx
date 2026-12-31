import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type ClipView_Serialize, type JobState, type MediaView_Serialize, mockCommands } from "@/bindings";
import { formatEta } from "@/features/export/eta";
import { formatBytes } from "@/features/preferences/preferences";
import {
  finishUpscale,
  startUpscaleSync,
  type UpscaleJob,
  upscaleProgress,
  upscaleWaiting,
  useUpscaleStore,
} from "@/features/upscale/upscale";
import { t } from "@/i18n";
import { jobResults } from "@/ipc/jobResults";
import { FLICKS_PER_SECOND } from "@/lib/time";
import { initialJobListState, useJobStore } from "@/stores/jobStore";
import { useToastStore } from "@/stores/toastStore";
import { useUiStore } from "@/stores/uiStore";

import { clip, media, track, visual } from "./testProject";
import { UpscaleSection } from "./UpscaleSection";

const tr = t.inspector.upscale;
const MINUTE = 60 * FLICKS_PER_SECOND;
/** 10 s of 1280 x 720; the clip uses its first 2 s. */
const video: MediaView_Serialize = {
  ...media("v", "video", [1280, 720]),
  upscale: { width: 2560, height: 1440, bytesPerMinute: 600_000_000 },
};
const enhanced = { id: "u1", shown: true, complete: true };
const job: UpscaleJob = {
  id: "job-1",
  clip: "a",
  progress: null,
  cancelling: false,
  waiting: false,
  left: null,
  clock: null,
};

let calls: unknown[];
const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));
const toasts = () => useToastStore.getState().toasts;
const text = (id: string) => screen.getByTestId(id).textContent;
const progress = (value: number, now: number) =>
  act(() => upscaleProgress({ jobId: "job-1", stage: "upscaling", progress: value }, now));
const listed = (revision: number, state: JobState) =>
  act(() =>
    useJobStore.getState().applyList({
      revision,
      jobs: [{ id: "job-1", kind: "upscale", stage: "upscaling", state, progress: null, subject: null }],
    }),
  );

function show(overrides: Partial<ClipView_Serialize> = {}, file = video, locked = false) {
  const each = clip("a", { visual: visual(), ...overrides });
  return render(
    <UpscaleSection item={{ clip: each, track: track("main", "video", [each], locked), media: file }} />,
  );
}

beforeEach(() => {
  calls = [];
  mockCommands({
    startUpscale: (args) => (calls.push(["start", args]), "job-1"),
    showUpscale: (args) => (calls.push(["show", args]), null),
    removeUpscales: (args) => (calls.push(["remove", args]), null),
    cancelJob: (args) => (calls.push(["cancel", args]), null),
  });
});

afterEach(() => {
  useUpscaleStore.setState({ job: null });
  useJobStore.setState(initialJobListState);
  useToastStore.setState({ toasts: [] });
  useUiStore.setState({ upscaleRequested: false });
});

describe("UpscaleSection (F4.05)", () => {
  it("tells the new size, the disk space and that small text may come out wrong", () => {
    show();
    expect(text("upscale-size")).toBe("1280 × 720 → 2560 × 1440");
    // The 2 s it uses and the spare second after them: 3 s of a minute.
    expect(text("upscale-hint")).toBe(tr.hint(formatBytes("30000000")));
    expect(text("upscale-hint")).toContain("small text may come out wrong");
    expect(screen.getByTestId("upscale-button")).toBeEnabled();
    expect(screen.queryByTestId("upscale-toggle")).toBeNull();
  });

  it("is there for freeze frames, but not for photos and looping stickers", () => {
    const freeze = show({ source: { kind: "freeze", media: "v", sourceTime: MINUTE / 60 }, sourceEnd: null });
    expect(text("upscale-hint")).toBe(tr.hint(formatBytes("20000000")));
    freeze.unmount();
    const photo = show({}, { ...video, kind: "image" });
    expect(screen.queryByTestId("upscale-section")).toBeNull();
    photo.unmount();
    const { source } = clip("a");
    if (source.kind !== "media") throw new Error("a media clip");
    show({ source: { ...source, loopLen: 5 } });
    expect(screen.queryByTestId("upscale-section")).toBeNull();
  });

  it("runs, shows the progress and says when it is done", async () => {
    show();
    fireEvent.click(screen.getByTestId("upscale-button"));
    await settle();
    expect(calls).toEqual([["start", { clip: "a" }]]);
    expect(screen.queryByTestId("upscale-button")).toBeNull();
    progress(0.5, 0);
    expect(screen.getByTestId("upscale-progress").getAttribute("aria-valuenow")).toBe("50");
    jobResults.finished({ jobId: "job-1", result: { Ok: null } });
    await settle();
    expect(toasts()).toMatchObject([{ tone: "success", text: tr.done }]);
    expect(screen.queryByTestId("upscale-progress")).toBeNull();
  });

  it("estimates the time left from 5 % on, without the time it waited", () => {
    useUpscaleStore.setState({ job });
    show();
    progress(0, 1_000);
    progress(0.04, 41_000);
    expect(screen.queryByTestId("upscale-left")).toBeNull();
    progress(0.1, 101_000);
    expect(text("upscale-left")).toBe(formatEta(900_000));
    act(() => upscaleWaiting(true, 101_000));
    expect(text("upscale-left")).toBe(t.jobs.paused);
    act(() => upscaleWaiting(false, 900_000));
    progress(0.2, 1_000_000);
    expect(text("upscale-left")).toBe(formatEta(800_000));
  });

  it("learns from the job list that the job waits", () => {
    const stop = startUpscaleSync();
    useUpscaleStore.setState({ job });
    show();
    listed(1, "paused");
    expect(text("upscale-left")).toBe(t.jobs.paused);
    listed(2, "running");
    expect(screen.queryByTestId("upscale-left")).toBeNull();
    stop();
  });

  it("cancels without a toast and can start again", async () => {
    show();
    fireEvent.click(screen.getByTestId("upscale-button"));
    await settle();
    fireEvent.click(screen.getByTestId("upscale-progress-cancel"));
    await settle();
    expect(calls.at(-1)).toEqual(["cancel", { id: "job-1" }]);
    expect(screen.getByTestId("upscale-progress-cancel")).toBeDisabled();
    jobResults.finished({ jobId: "job-1", result: { Err: { kind: "cancelled", message: "" } } });
    await settle();
    expect(toasts()).toEqual([]);
    expect(screen.getByTestId("upscale-button")).toBeEnabled();
  });

  it.each([
    ["unavailable", tr.unavailable],
    ["busy", tr.busy],
    ["diskFull", t.errors.kinds.diskFull],
  ])("explains a start that fails: %s", async (kind, detail) => {
    mockCommands({ startUpscale: () => Promise.reject(Object.assign(new Error(), { kind })) });
    show();
    fireEvent.click(screen.getByTestId("upscale-button"));
    await settle();
    expect(toasts()).toMatchObject([{ tone: "error", text: tr.failed, detail }]);
    expect(screen.getByTestId("upscale-button")).toBeEnabled();
  });

  it.each([
    ["stale", t.inspector.framing.clipChanged],
    ["unavailable", tr.unavailable],
    ["io", t.errors.kinds.io],
  ] as const)("explains a run that fails: %s", (kind, detail) => {
    finishUpscale("job-1", { kind, message: "" });
    expect(toasts()).toMatchObject([{ tone: "error", text: tr.failed, detail }]);
  });

  it("cannot start when locked, offline, not eligible, too long, or while another clip is upscaled", () => {
    const refused = (reason: string, ...args: Parameters<typeof show>) => {
      const { unmount } = show(...args);
      expect(text("upscale-hint")).toBe(reason);
      expect(screen.getByTestId("upscale-button")).toBeDisabled();
      unmount();
    };
    refused(t.errors.kinds.trackLocked, {}, video, true);
    refused(t.inspector.faceBlur.offline, {}, { ...video, status: "offline" });
    refused(tr.unavailable, {}, { ...video, upscale: null });
    refused(tr.unavailable, { sourceEnd: 6 * MINUTE }, { ...video, duration: 9 * MINUTE });
    useUpscaleStore.setState({ job: { ...job, clip: "b" } });
    refused(tr.busy);
  });

  it("switches between the original and the enhanced picture without a run", async () => {
    const { unmount } = show({ upscale: enhanced });
    expect(text("upscale-state")).toBe(tr.enhanced);
    expect(screen.queryByTestId("upscale-button")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: tr.showOriginal }));
    unmount();
    show({ upscale: { ...enhanced, shown: false } });
    expect(text("upscale-state")).toBe(tr.original);
    fireEvent.click(screen.getByRole("button", { name: tr.showEnhanced }));
    await settle();
    expect(calls).toEqual([
      ["show", { clip: "a", upscale: "u1", shown: false }],
      ["show", { clip: "a", upscale: "u1", shown: true }],
    ]);
  });

  it("removes the enhanced version of the video, but not on a locked track", async () => {
    const { unmount } = show({ upscale: enhanced });
    fireEvent.click(screen.getByRole("button", { name: tr.remove }));
    await settle();
    expect(calls).toEqual([["remove", { media: "v" }]]);
    unmount();
    show({ upscale: enhanced }, video, true);
    expect(screen.getByTestId("upscale-toggle")).toBeDisabled();
    expect(screen.getByTestId("upscale-remove")).toBeDisabled();
  });

  it("offers a new run when the clip shows more than was upscaled", () => {
    show({ upscale: { ...enhanced, complete: false } });
    expect(text("upscale-incomplete")).toBe(tr.incomplete);
    expect(screen.getByTestId("upscale-toggle")).toBeEnabled();
    expect(screen.getByTestId("upscale-button")).toBeEnabled();
  });

  it("comes into view when the clip menu asks for it", () => {
    const scrolled = vi.fn();
    Element.prototype.scrollIntoView = scrolled;
    useUiStore.setState({ upscaleRequested: true });
    show();
    expect(scrolled).toHaveBeenCalledOnce();
    expect(useUiStore.getState().upscaleRequested).toBe(false);
  });
});
