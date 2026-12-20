import { describe, expect, it } from "vitest";

import {
  CLOSED,
  isRecording,
  type RecorderEvent,
  type RecorderPhase,
  recorderReducer,
  signalCheck,
} from "./recorderMachine";

const run = (events: RecorderEvent[], from: RecorderPhase = CLOSED) => events.reduce(recorderReducer, from);

describe("recorderReducer", () => {
  it("opens, counts down 3-2-1, records, stops and returns to monitoring", () => {
    let phase = run([{ type: "open" }, { type: "opened" }]);
    expect(phase).toEqual({ kind: "monitoring" });
    phase = recorderReducer(phase, { type: "record", countdown: true });
    expect(phase).toEqual({ kind: "countdown", remaining: 3 });
    phase = run([{ type: "tick" }, { type: "tick" }], phase);
    expect(phase).toEqual({ kind: "countdown", remaining: 1 });
    phase = recorderReducer(phase, { type: "tick" });
    expect(phase).toEqual({ kind: "starting" });
    phase = recorderReducer(phase, { type: "status", state: "recording" });
    expect(phase).toEqual({ kind: "recording" });
    phase = recorderReducer(phase, { type: "stop" });
    expect(phase).toEqual({ kind: "finishing" });
    // The recorder keeps monitoring while the take is added; the panel waits for the job.
    expect(recorderReducer(phase, { type: "status", state: "monitoring" })).toEqual({ kind: "finishing" });
    expect(recorderReducer(phase, { type: "finished" })).toEqual({ kind: "monitoring" });
  });

  it("starts at once without the countdown, and goes back when the start failed", () => {
    const monitoring: RecorderPhase = { kind: "monitoring" };
    expect(recorderReducer(monitoring, { type: "record", countdown: false })).toEqual({ kind: "starting" });
    expect(run([{ type: "record", countdown: false }, { type: "startFailed" }], monitoring)).toEqual(
      monitoring,
    );
  });

  it("Escape or Stop during the countdown returns to monitoring", () => {
    const countdown: RecorderPhase = { kind: "countdown", remaining: 2 };
    expect(recorderReducer(countdown, { type: "cancelCountdown" })).toEqual({ kind: "monitoring" });
    expect(recorderReducer(countdown, { type: "stop" })).toEqual({ kind: "monitoring" });
  });

  it("reports why opening failed, and ignores a late result after close", () => {
    expect(run([{ type: "open" }, { type: "openFailed", failure: "blocked" }])).toEqual({
      kind: "failed",
      failure: "blocked",
    });
    expect(run([{ type: "open" }, { type: "close" }, { type: "opened" }])).toEqual(CLOSED);
  });

  it("treats a closed status while open as a lost device", () => {
    expect(recorderReducer({ kind: "recording" }, { type: "status", state: "closed" })).toEqual({
      kind: "failed",
      failure: "lost",
    });
    expect(recorderReducer(CLOSED, { type: "status", state: "closed" })).toEqual(CLOSED);
  });

  it("does not record unless monitoring", () => {
    expect(recorderReducer({ kind: "opening" }, { type: "record", countdown: true })).toEqual({
      kind: "opening",
    });
  });

  it("disables the editor from the countdown to the end of the take", () => {
    expect(isRecording({ kind: "monitoring" })).toBe(false);
    expect(isRecording({ kind: "countdown", remaining: 3 })).toBe(true);
    expect(isRecording({ kind: "starting" })).toBe(true);
    expect(isRecording({ kind: "recording" })).toBe(true);
    expect(isRecording({ kind: "finishing" })).toBe(false);
  });
});

describe("signalCheck", () => {
  it("shows the hint after 3 s without a non-zero peak", () => {
    expect(signalCheck(0, 0, 2999)).toEqual({ lastSignalAt: 0, noSignal: false });
    expect(signalCheck(0, 0, 3000)).toEqual({ lastSignalAt: 0, noSignal: true });
    expect(signalCheck(0, 0.01, 5000)).toEqual({ lastSignalAt: 5000, noSignal: false });
    expect(signalCheck(0, null, 4000).noSignal).toBe(true);
  });
});
