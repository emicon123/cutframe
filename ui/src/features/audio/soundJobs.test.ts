import { beforeEach, describe, expect, it } from "vitest";

import { mockCommands, type SoundJobReport } from "@/bindings";
import { t } from "@/i18n";
import { jobResults } from "@/ipc/jobResults";
import { useToastStore } from "@/stores/toastStore";

import {
  cancelSoundJob,
  rememberSoundReport,
  soundJobProgress,
  type SoundJobRequest,
  soundJobToast,
  startSoundJob,
  useSoundJobStore,
} from "./soundJobs";

const report = (overrides: Partial<SoundJobReport> = {}): SoundJobReport => ({
  jobId: "job-1",
  changed: 0,
  skipped: 0,
  limited: 0,
  integrated: null,
  ...overrides,
});

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));
let calls: [string, unknown][];

beforeEach(() => {
  calls = [];
  useSoundJobStore.setState({ job: null, target: -14 });
  useToastStore.setState({ toasts: [] });
  mockCommands({
    normalizeLoudness: (args) => (calls.push(["normalizeLoudness", args]), "job-1"),
    normalizeClips: (args) => (calls.push(["normalizeClips", args]), "job-1"),
    reduceNoise: (args) => (calls.push(["reduceNoise", args]), "job-1"),
    cancelJob: (args) => (calls.push(["cancelJob", args]), null),
  });
});

describe("soundJobToast", () => {
  it("says how loud the timeline is and whether the target was reached", () => {
    const request = { kind: "timeline", target: -14 } as const;
    expect(soundJobToast(request, report({ integrated: -14.2 }))).toEqual({
      tone: "success",
      text: t.soundJobs.reached(t.loudness.lufs("−14.2")),
    });
    expect(soundJobToast(request, report({ integrated: -20 }))).toMatchObject({
      tone: "info",
      detail: t.soundJobs.notReached(t.loudness.lufs("−14.0")),
    });
    expect(soundJobToast(request, report()).text).toBe(t.soundJobs.silent);
  });

  it("counts the clips that were edited, left alone and too quiet for the target", () => {
    const request: SoundJobRequest = { kind: "clips", clips: [], target: -14 };
    expect(soundJobToast(request, report({ changed: 2, skipped: 1, limited: 1 }))).toEqual({
      tone: "success",
      text: t.soundJobs.clipsNormalized(2),
      detail: `${t.soundJobs.withoutSound(1)} ${t.soundJobs.limited(1)}`,
    });
    expect(soundJobToast({ kind: "noise", clips: [] }, report({ skipped: 1 })).text).toBe(
      t.soundJobs.noNoiseFound,
    );
  });
});

describe("startSoundJob", () => {
  it("follows one job at a time to its toast", async () => {
    await startSoundJob({ kind: "clips", clips: ["a"], target: -16 });
    await startSoundJob({ kind: "noise", clips: ["a"] });
    expect(calls).toEqual([["normalizeClips", { clips: ["a"], target: -16 }]]);
    soundJobProgress({ jobId: "other", stage: "measuringLoudness", progress: 0.9 });
    soundJobProgress({ jobId: "job-1", stage: "measuringLoudness", progress: 0.5 });
    expect(useSoundJobStore.getState().job?.progress).toBe(0.5);

    rememberSoundReport(report({ changed: 1 }));
    jobResults.finished({ jobId: "job-1", result: { Ok: null } });
    await flush();
    expect(useSoundJobStore.getState().job).toBeNull();
    expect(useToastStore.getState().toasts.map((toast) => toast.text)).toEqual([
      t.soundJobs.clipsNormalized(1),
    ]);
  });

  it("says nothing when it is cancelled and why when it fails", async () => {
    await startSoundJob({ kind: "timeline", target: -14 });
    cancelSoundJob();
    await flush();
    expect(calls.at(-1)?.[0]).toBe("cancelJob");
    jobResults.finished({ jobId: "job-1", result: { Err: { kind: "cancelled", message: "" } } });
    await flush();
    expect(useToastStore.getState().toasts).toEqual([]);

    await startSoundJob({ kind: "noise", clips: ["a"] });
    jobResults.finished({ jobId: "job-1", result: { Err: { kind: "internal", message: "x" } } });
    await flush();
    expect(useToastStore.getState().toasts[0]).toMatchObject({
      tone: "error",
      text: t.soundJobs.noiseFailed,
    });
  });
});
