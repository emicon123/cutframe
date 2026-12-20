/**
 * The Voiceover panel's states (F2.78, design `audio-basics.md` §6.4), as a pure reducer:
 * `closed → opening → monitoring → countdown → starting → recording → finishing → monitoring`.
 * Escape during the countdown goes back to monitoring; Stop or Discard during a take ends it.
 * `recorder-status` events from Rust confirm or correct the state (a take that started, a lost
 * device). The controller (`voiceoverStore.ts`) runs the commands and the countdown timer.
 */
import type { RecorderState } from "@/bindings";

/** Seconds counted down before a take, when the countdown is on. */
export const COUNTDOWN_SECONDS = 3;

/** Why the panel has no working input. */
export type RecorderFailure =
  /** No input device at all. */
  | "noDevices"
  /** The operating system denied microphone access (`microphoneBlocked`). */
  | "blocked"
  /** The device could not be opened (`unavailable` or another error). */
  | "openFailed"
  /** The device went away while open (`recorder-status` `closed`). */
  | "lost";

export type RecorderPhase =
  | { kind: "closed" }
  | { kind: "opening" }
  | { kind: "failed"; failure: RecorderFailure }
  | { kind: "monitoring" }
  | { kind: "countdown"; remaining: number }
  /** `startRecording` was sent; waiting for it (and the `recording` status). */
  | { kind: "starting" }
  | { kind: "recording" }
  /** Stop or Discard was sent; waiting for the take to be added or dropped. */
  | { kind: "finishing" };

export type RecorderEvent =
  | { type: "open" }
  | { type: "opened" }
  | { type: "openFailed"; failure: RecorderFailure }
  | { type: "record"; countdown: boolean }
  | { type: "tick" }
  | { type: "cancelCountdown" }
  | { type: "startFailed" }
  | { type: "stop" }
  | { type: "finished" }
  | { type: "status"; state: RecorderState }
  | { type: "close" };

export const CLOSED: RecorderPhase = { kind: "closed" };

export function recorderReducer(phase: RecorderPhase, event: RecorderEvent): RecorderPhase {
  switch (event.type) {
    case "open":
      return { kind: "opening" };
    case "close":
      return CLOSED;
    case "opened":
      return phase.kind === "opening" ? { kind: "monitoring" } : phase;
    case "openFailed":
      return phase.kind === "opening" ? { kind: "failed", failure: event.failure } : phase;
    case "record":
      if (phase.kind !== "monitoring") return phase;
      return event.countdown ? { kind: "countdown", remaining: COUNTDOWN_SECONDS } : { kind: "starting" };
    case "tick":
      if (phase.kind !== "countdown") return phase;
      return phase.remaining > 1
        ? { kind: "countdown", remaining: phase.remaining - 1 }
        : { kind: "starting" };
    case "cancelCountdown":
      return phase.kind === "countdown" ? { kind: "monitoring" } : phase;
    case "startFailed":
      return phase.kind === "starting" ? { kind: "monitoring" } : phase;
    case "stop":
      if (phase.kind === "countdown") return { kind: "monitoring" };
      return phase.kind === "recording" || phase.kind === "starting" ? { kind: "finishing" } : phase;
    case "finished":
      return phase.kind === "finishing" ? { kind: "monitoring" } : phase;
    case "status":
      switch (event.state) {
        case "recording":
          return phase.kind === "starting" || phase.kind === "monitoring" ? { kind: "recording" } : phase;
        case "monitoring":
          // A take that ended without the panel asking (Rust stopped it): back to monitoring.
          return phase.kind === "recording" || phase.kind === "starting" ? { kind: "monitoring" } : phase;
        case "closed":
          return phase.kind === "closed" || phase.kind === "opening" || phase.kind === "failed"
            ? phase
            : { kind: "failed", failure: "lost" };
      }
  }
}

/** A take is coming or running: the rest of the editor is disabled. */
export function isRecording(phase: RecorderPhase): boolean {
  return phase.kind === "countdown" || phase.kind === "starting" || phase.kind === "recording";
}

/** How long the input may be silent (ms) before the panel suggests checking the microphone. */
export const NO_SIGNAL_MS = 3000;

/**
 * Tracks silence of the input: the time the last non-zero peak arrived (or the panel opened).
 * Returns the new mark and whether the hint shows.
 */
export function signalCheck(
  lastSignalAt: number,
  peak: number | null | undefined,
  now: number,
): { lastSignalAt: number; noSignal: boolean } {
  const at = (peak ?? 0) > 0 ? now : lastSignalAt;
  return { lastSignalAt: at, noSignal: now - at >= NO_SIGNAL_MS };
}
