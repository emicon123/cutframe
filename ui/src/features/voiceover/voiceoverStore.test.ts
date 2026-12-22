import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type AudioInput, type InputChannel, mockCommands } from "@/bindings";
import { jobResults } from "@/ipc/jobResults";
import { meters, RECORDER_INPUT } from "@/features/audio/meters";
import type { Preferences } from "@/features/preferences/preferences";
import { usePreferencesStore } from "@/features/preferences/preferencesStore";
import { useUiStore } from "@/stores/uiStore";

import {
  applyRecorderStatus,
  applyStopProgress,
  closeVoiceover,
  discard,
  openVoiceover,
  pickInput,
  record,
  setPlayTimeline,
  startRecorder,
  stop,
  useVoiceoverStore,
} from "./voiceoverStore";

const MIC: AudioInput = { id: "mic", name: "USB mic", isDefault: false, channels: 2 };
const BUILT_IN: AudioInput = { id: "built-in", name: "Built-in", isDefault: true, channels: 1 };

const PREFS: Preferences = {
  schemaVersion: 6,
  autosaveInterval: null,
  defaultImageDuration: 0,
  defaultTransitionDuration: 0,
  language: "en",
  cacheDir: "",
  favoriteEffects: [],
  recordingInput: "mic",
  recordingChannel: "first",
  recordingCountdown: true,
  recordingTimelineSound: false,
  recordingLatency: 0,
  recordingPlayTimeline: true,
  useProxies: true,
  autoProxies: true,
  autoRenderCache: true,
  videoCacheLimitGb: 20,
};

let calls: [string, unknown][];
let devices: AudioInput[];
let openError: unknown;

const sent = (name: string) => calls.filter(([command]) => command === name).map(([, args]) => args);
const flush = () => new Promise((resolve) => setTimeout(resolve, 0));
const phase = () => useVoiceoverStore.getState().phase;

beforeEach(() => {
  calls = [];
  devices = [BUILT_IN, MIC];
  openError = null;
  usePreferencesStore.setState({ preferences: PREFS });
  mockCommands({
    listAudioInputs: () => devices,
    openRecorder: (args: { input: string | null; channel: InputChannel }) => {
      calls.push(["openRecorder", args]);
      // eslint-disable-next-line @typescript-eslint/only-throw-error -- an IpcError is a plain object
      if (openError) throw openError;
      return { input: args.input ?? "built-in", name: "x", sampleRate: 48000, channels: 1 };
    },
    closeRecorder: () => (calls.push(["closeRecorder", null]), null),
    startRecording: (args: unknown) => (calls.push(["startRecording", args]), null),
    discardRecording: () => (calls.push(["discardRecording", null]), null),
    stopRecording: () => (calls.push(["stopRecording", null]), "stop-job"),
    setPreferences: (args) => {
      calls.push(["setPreferences", args]);
      return { ...PREFS, ...args.preferences };
    },
  });
});

afterEach(() => {
  vi.useRealTimers();
  closeVoiceover();
  meters.reset();
  usePreferencesStore.setState({ preferences: null });
});

describe("pickInput", () => {
  it("keeps a remembered device only while it is connected", () => {
    expect(pickInput([BUILT_IN, MIC], "mic")).toBe("mic");
    expect(pickInput([BUILT_IN], "mic")).toBeNull();
    expect(pickInput([BUILT_IN], null)).toBeNull();
  });
});

describe("voiceover controller", () => {
  it("opens the remembered device and channel and starts monitoring", async () => {
    openVoiceover();
    expect(useUiStore.getState().voiceoverOpen).toBe(true);
    await flush();
    expect(sent("openRecorder")).toEqual([{ input: "mic", channel: "first" }]);
    expect(phase()).toEqual({ kind: "monitoring" });
    closeVoiceover();
    expect(sent("closeRecorder")).toHaveLength(1);
    expect(useUiStore.getState().voiceoverOpen).toBe(false);
  });

  it("falls back to the default device when the remembered one is gone", async () => {
    devices = [BUILT_IN];
    await startRecorder();
    expect(sent("openRecorder")).toEqual([{ input: null, channel: "first" }]);
  });

  it("reports a blocked microphone and a missing device", async () => {
    openError = { kind: "microphoneBlocked", message: "denied" };
    await startRecorder();
    expect(phase()).toEqual({ kind: "failed", failure: "blocked" });
    devices = [];
    await startRecorder();
    expect(phase()).toEqual({ kind: "failed", failure: "noDevices" });
  });

  it("counts down, then records with the timeline-sound preference; Discard ends the take", async () => {
    await startRecorder();
    vi.useFakeTimers();
    record();
    expect(phase()).toEqual({ kind: "countdown", remaining: 3 });
    expect(useUiStore.getState().recording).toBe(true);
    await vi.advanceTimersByTimeAsync(3000);
    expect(sent("startRecording")).toEqual([{ timelineSound: false, playTimeline: true }]);
    expect(phase()).toEqual({ kind: "recording" });
    await discard();
    expect(sent("discardRecording")).toHaveLength(1);
    expect(phase()).toEqual({ kind: "monitoring" });
    expect(useUiStore.getState().recording).toBe(false);
  });

  it("follows recorder-status: meter, length, problems and a lost device", async () => {
    await startRecorder();
    applyRecorderStatus({ state: "monitoring", peak: 0.5, recorded: 0 }, 1000);
    expect(meters.get(RECORDER_INPUT).level).toBeGreaterThan(-7);
    applyRecorderStatus({ state: "monitoring", peak: 0, recorded: 0, problem: "droppedAudio" }, 2000);
    expect(useVoiceoverStore.getState().problem).toBe("droppedAudio");
    expect(useVoiceoverStore.getState().noSignal).toBe(false);
    applyRecorderStatus({ state: "monitoring", peak: 0, recorded: 0 }, 4000);
    expect(useVoiceoverStore.getState().noSignal).toBe(true);
    applyRecorderStatus({ state: "closed", peak: null, recorded: 0 }, 5000);
    expect(phase()).toEqual({ kind: "failed", failure: "lost" });
  });

  it("records over a paused timeline when Play the timeline is off, and remembers it", async () => {
    usePreferencesStore.setState({ preferences: { ...PREFS, recordingCountdown: false } });
    setPlayTimeline(false);
    expect(usePreferencesStore.getState().preferences?.recordingPlayTimeline).toBe(false);
    await flush();
    expect(sent("setPreferences")).toMatchObject([{ preferences: { recordingPlayTimeline: false } }]);
    await startRecorder();
    record();
    await flush();
    expect(sent("startRecording")).toEqual([{ timelineSound: false, playTimeline: false }]);
  });

  it("shows the alignment of a stopped take until the stop job ends", async () => {
    usePreferencesStore.setState({ preferences: { ...PREFS, recordingCountdown: false } });
    await startRecorder();
    record();
    await flush();
    const stopped = stop();
    expect(phase()).toEqual({ kind: "finishing" });
    applyStopProgress({ stage: "aligningTake", progress: null });
    expect(useVoiceoverStore.getState().aligning).toBeNull();
    applyStopProgress({ stage: "aligningTake", progress: 0.4 });
    expect(useVoiceoverStore.getState().aligning).toBe(0.4);
    applyStopProgress({ stage: "probing", progress: null });
    expect(useVoiceoverStore.getState().aligning).toBe(false);
    applyStopProgress({ stage: "aligningTake", progress: 0.9 });
    await flush();
    jobResults.finished({ jobId: "stop-job", result: { Ok: null } });
    await stopped;
    expect(phase()).toEqual({ kind: "monitoring" });
    expect(useVoiceoverStore.getState().aligning).toBe(false);
    // Outside a finishing take, progress of other jobs changes nothing.
    applyStopProgress({ stage: "aligningTake", progress: 0.5 });
    expect(useVoiceoverStore.getState().aligning).toBe(false);
  });
});
