/**
 * The Voiceover panel's controller (F2.78, design `audio-basics.md` §6.4): opens and closes the
 * recorder, runs the countdown, starts, stops and discards takes, and follows `recorder-status`.
 * The panel reads this store; the input meter goes through `meters` (key `RECORDER_INPUT`) and
 * the take's length through a store subscription, so neither re-renders the panel per event.
 * The device, channel, countdown, play-timeline and timeline-sound choices are kept in the
 * preferences. While a stopped take is aligned to the timeline (drift correction, design
 * `audio-polish.md` §6.5) the panel shows the stop job's progress.
 */
import { create } from "zustand";

import {
  type AudioInput,
  commands,
  events,
  type InputChannel,
  type JobProgress_Deserialize,
  type RecorderInfo,
  type RecorderProblem,
  type RecorderStatus_Deserialize,
  type Time,
} from "@/bindings";
import { meters, RECORDER_INPUT } from "@/features/audio/meters";
import { openPanel } from "@/features/editor/layout";
import type { Preferences } from "@/features/preferences/preferences";
import {
  loadPreferences,
  savePreferences,
  usePreferencesStore,
} from "@/features/preferences/preferencesStore";
import { isIpcError, logError } from "@/ipc/errors";
import { waitForJob } from "@/ipc/jobResults";
import { useAppStore } from "@/stores/appStore";
import { useUiStore } from "@/stores/uiStore";

import {
  CLOSED,
  isRecording,
  type RecorderEvent,
  type RecorderFailure,
  type RecorderPhase,
  recorderReducer,
  signalCheck,
} from "./recorderMachine";

export type VoiceoverState = {
  phase: RecorderPhase;
  devices: AudioInput[];
  /** The open device, from `openRecorder`. */
  info: RecorderInfo | null;
  channel: InputChannel;
  /** Length of the running take (0 while monitoring). Not for React selectors: it changes 30×/s. */
  recorded: Time;
  problem: RecorderProblem | null;
  /** The input has been silent for `NO_SIGNAL_MS`. */
  noSignal: boolean;
  lastSignalAt: number;
  /**
   * While finishing: the stop job is aligning the take (stage `aligningTake`), with its progress
   * 0..=1 (`null` when not known yet); `false` otherwise.
   */
  aligning: number | null | false;
};

const INITIAL: VoiceoverState = {
  phase: CLOSED,
  devices: [],
  info: null,
  channel: "mix",
  recorded: 0,
  problem: null,
  noSignal: false,
  lastSignalAt: 0,
  aligning: false,
};

export const useVoiceoverStore = create<VoiceoverState>()(() => INITIAL);

const state = () => useVoiceoverStore.getState();

function dispatch(event: RecorderEvent): void {
  const phase = recorderReducer(state().phase, event);
  if (phase !== state().phase) useVoiceoverStore.setState({ phase });
  const recording = isRecording(phase);
  if (useUiStore.getState().recording !== recording) useUiStore.getState().setRecording(recording);
}

// ── Preferences ───────────────────────────────────────────────────────────────────────────────

const prefs = (): Preferences | null => usePreferencesStore.getState().preferences;

/** Remembers a recording choice; a failure is only logged (the choice still applies now). */
function remember(patch: Partial<Preferences>): void {
  const current = prefs();
  // Shown at once (a checkbox must not wait for the round trip); Rust's answer replaces it.
  if (current) usePreferencesStore.setState({ preferences: { ...current, ...patch } });
  void (async () => {
    const base = current ?? (await loadPreferences());
    if (base) await savePreferences({ ...base, ...patch });
  })().catch((error: unknown) => {
    if (current) usePreferencesStore.setState({ preferences: current });
    logError(error);
  });
}

export const countdownOn = (p: Preferences | null): boolean => p?.recordingCountdown ?? true;
export const timelineSoundOn = (p: Preferences | null): boolean => p?.recordingTimelineSound ?? true;
export const playTimelineOn = (p: Preferences | null): boolean => p?.recordingPlayTimeline ?? true;

export function setCountdown(on: boolean): void {
  remember({ recordingCountdown: on });
}

export function setTimelineSound(on: boolean): void {
  remember({ recordingTimelineSound: on });
}

export function setPlayTimeline(on: boolean): void {
  remember({ recordingPlayTimeline: on });
}

// ── Opening and closing ───────────────────────────────────────────────────────────────────────

/** Bumped on every open and close, so a late answer of an older `openRecorder` is dropped. */
let session = 0;

function failureOf(error: unknown): RecorderFailure {
  if (isIpcError(error) && error.kind === "microphoneBlocked") return "blocked";
  return "openFailed";
}

/** The device to open: the remembered one when it is still there, else the system default. */
export function pickInput(
  devices: readonly AudioInput[],
  remembered: string | null | undefined,
): string | null {
  return remembered && devices.some((device) => device.id === remembered) ? remembered : null;
}

async function openDevice(input: string | null, channel: InputChannel): Promise<void> {
  const mine = ++session;
  dispatch({ type: "open" });
  useVoiceoverStore.setState({ channel, problem: null, noSignal: false, lastSignalAt: performance.now() });
  try {
    const info = await commands.openRecorder(input, channel);
    if (mine !== session) return;
    useVoiceoverStore.setState({ info });
    dispatch({ type: "opened" });
  } catch (error) {
    if (mine !== session) return;
    logError(error);
    dispatch({ type: "openFailed", failure: failureOf(error) });
  }
}

/** Lists the inputs and opens the remembered (or default) one. Also "Try again". */
export async function startRecorder(): Promise<void> {
  const mine = ++session;
  dispatch({ type: "open" });
  let devices: AudioInput[];
  try {
    devices = await commands.listAudioInputs();
  } catch (error) {
    if (mine !== session) return;
    logError(error);
    dispatch({ type: "openFailed", failure: "openFailed" });
    return;
  }
  if (mine !== session) return;
  useVoiceoverStore.setState({ devices });
  if (devices.length === 0) {
    dispatch({ type: "openFailed", failure: "noDevices" });
    return;
  }
  const p = prefs();
  await openDevice(pickInput(devices, p?.recordingInput), p?.recordingChannel ?? "mix");
}

/** Edit → Record voiceover…: the panel takes the inspector column and the input meter starts. */
export function openVoiceover(): void {
  if (useUiStore.getState().voiceoverOpen) return;
  useUiStore.getState().setVoiceoverOpen(true);
  openPanel("inspector");
  void startRecorder();
}

/** Closes the panel and the recorder (an active take is discarded by Rust). */
export function closeVoiceover(): void {
  session++;
  stopCountdown();
  const wasOpen = state().phase.kind !== "closed";
  dispatch({ type: "close" });
  useVoiceoverStore.setState({ info: null, recorded: 0, problem: null, noSignal: false, aligning: false });
  useUiStore.getState().setVoiceoverOpen(false);
  if (wasOpen) commands.closeRecorder().catch(logError);
}

export function toggleVoiceover(): void {
  if (useUiStore.getState().voiceoverOpen) closeVoiceover();
  else openVoiceover();
}

/** Picks another device (`null`: the system default) and remembers it. */
export function selectInput(input: string | null): void {
  remember({ recordingInput: input });
  void openDevice(input, state().channel);
}

/** Picks the input channel and remembers it. */
export function selectChannel(channel: InputChannel): void {
  remember({ recordingChannel: channel });
  void openDevice(state().info?.input ?? null, channel);
}

// ── Takes ─────────────────────────────────────────────────────────────────────────────────────

let countdownTimer: ReturnType<typeof setInterval> | null = null;

function stopCountdown(): void {
  if (countdownTimer !== null) clearInterval(countdownTimer);
  countdownTimer = null;
}

async function startTake(): Promise<void> {
  try {
    await commands.startRecording(timelineSoundOn(prefs()), playTimelineOn(prefs()));
    // The `recording` status normally comes first; this covers it arriving late.
    dispatch({ type: "status", state: "recording" });
  } catch (error) {
    dispatch({ type: "startFailed" });
    useAppStore.getState().reportError(error);
  }
}

/** Record (button or R): after the countdown when it is on, the take and playback start. */
export function record(): void {
  if (state().phase.kind !== "monitoring") return;
  const countdown = countdownOn(prefs());
  useVoiceoverStore.setState({ problem: null, recorded: 0 });
  dispatch({ type: "record", countdown });
  if (!countdown) {
    void startTake();
    return;
  }
  countdownTimer = setInterval(() => {
    dispatch({ type: "tick" });
    if (state().phase.kind !== "countdown") {
      stopCountdown();
      if (state().phase.kind === "starting") void startTake();
    }
  }, 1000);
}

/** Stop (button, Space or Escape): ends the countdown, or keeps the take and adds it. */
export async function stop(): Promise<void> {
  const phase = state().phase;
  if (phase.kind === "countdown") {
    stopCountdown();
    dispatch({ type: "cancelCountdown" });
    return;
  }
  if (phase.kind !== "recording" && phase.kind !== "starting") return;
  dispatch({ type: "stop" });
  try {
    const job = await commands.stopRecording();
    const { error } = await waitForJob(job);
    if (error) useAppStore.getState().reportError(error);
  } catch (error) {
    useAppStore.getState().reportError(error);
  }
  useVoiceoverStore.setState({ aligning: false });
  dispatch({ type: "finished" });
}

/**
 * Follows the stop job while the take is being added: `aligningTake` shows its progress, any
 * later stage (`probing`) ends it. Only one take finishes at a time, so the job id is not needed
 * (its progress can arrive before `stopRecording` resolves).
 */
export function applyStopProgress(event: Pick<JobProgress_Deserialize, "stage" | "progress">): void {
  if (state().phase.kind !== "finishing") return;
  const aligning = event.stage === "aligningTake" ? (event.progress ?? null) : false;
  if (aligning !== state().aligning) useVoiceoverStore.setState({ aligning });
}

/** Discard: ends the take and deletes it; nothing is added. */
export async function discard(): Promise<void> {
  const phase = state().phase;
  if (phase.kind === "countdown") {
    stopCountdown();
    dispatch({ type: "cancelCountdown" });
    return;
  }
  if (phase.kind !== "recording" && phase.kind !== "starting") return;
  dispatch({ type: "stop" });
  try {
    await commands.discardRecording();
  } catch (error) {
    useAppStore.getState().reportError(error);
  }
  dispatch({ type: "finished" });
}

// ── recorder-status ───────────────────────────────────────────────────────────────────────────

/** Applies one `recorder-status` event at `now` (ms). */
export function applyRecorderStatus(status: RecorderStatus_Deserialize, now: number): void {
  if (state().phase.kind === "closed") return;
  meters.feed(RECORDER_INPUT, status.peak, now);
  const signal = signalCheck(state().lastSignalAt, status.peak, now);
  const problem = status.problem ?? null;
  const s = state();
  if (
    s.recorded !== status.recorded ||
    s.problem !== problem ||
    s.noSignal !== signal.noSignal ||
    s.lastSignalAt !== signal.lastSignalAt
  )
    useVoiceoverStore.setState({ recorded: status.recorded, problem, ...signal });
  if (status.state === "closed") stopCountdown();
  dispatch({ type: "status", state: status.state });
}

/** Feeds `recorder-status` and the stop job's progress into the panel. Returns a cleanup function. */
export function startVoiceoverSync(): () => void {
  const subscriptions = [
    events.recorderStatus.listen((event) => applyRecorderStatus(event.payload, performance.now())),
    events.jobProgress.listen((event) => applyStopProgress(event.payload)),
  ];
  for (const subscription of subscriptions) {
    subscription.catch(useAppStore.getState().reportError);
  }
  return () => {
    for (const subscription of subscriptions) {
      void subscription.then((unlisten) => unlisten()).catch(() => undefined);
    }
  };
}
