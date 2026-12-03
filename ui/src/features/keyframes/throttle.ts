/**
 * How often the inspector follows the playhead while something is animated (design `effects.md`
 * §6, `evaluateClip`): at most once per animation frame while paused or scrubbing, about every
 * 100 ms while playing, so playback never re-renders the inspector per frame. Also the queue of
 * `evaluateClip` calls: one batch in flight, the newest request waiting behind it.
 */
import type { ClipId, ClipValues, Time } from "@/bindings";

/** The inspector's update interval while playing. */
export const PLAYING_INTERVAL_MS = 100;

export type ThrottleTimers = {
  now: () => number;
  frame: (callback: () => void) => number;
  cancelFrame: (handle: number) => void;
  timeout: (callback: () => void, ms: number) => number;
  cancelTimeout: (handle: number) => void;
};

const browserTimers: ThrottleTimers = {
  now: () => performance.now(),
  frame: (callback) => requestAnimationFrame(callback),
  cancelFrame: (handle) => cancelAnimationFrame(handle),
  timeout: (callback, ms) => window.setTimeout(callback, ms),
  cancelTimeout: (handle) => window.clearTimeout(handle),
};

export type PlayheadThrottle = {
  /** A new playhead time; `playing` picks the rate. Only the latest time is emitted. */
  push: (time: Time, playing: boolean) => void;
  dispose: () => void;
};

export function createPlayheadThrottle(
  emit: (time: Time) => void,
  timers: ThrottleTimers = browserTimers,
): PlayheadThrottle {
  let latest: Time = 0;
  let pending: { kind: "frame" | "timeout"; handle: number } | null = null;
  let lastEmit = -Infinity;

  const fire = () => {
    pending = null;
    lastEmit = timers.now();
    emit(latest);
  };
  const cancel = () => {
    if (pending?.kind === "frame") timers.cancelFrame(pending.handle);
    if (pending?.kind === "timeout") timers.cancelTimeout(pending.handle);
    pending = null;
  };

  return {
    push(time, playing) {
      latest = time;
      // Paused again while a playing-rate update waits: show the frame at once (next frame).
      if (pending?.kind === "timeout" && !playing) cancel();
      if (pending) return;
      if (playing) {
        const wait = Math.max(0, lastEmit + PLAYING_INTERVAL_MS - timers.now());
        pending = { kind: "timeout", handle: timers.timeout(fire, wait) };
      } else {
        pending = { kind: "frame", handle: timers.frame(fire) };
      }
    },
    dispose: cancel,
  };
}

export type EvaluateRequest = { clips: readonly ClipId[]; at: Time; revision: number };

export type ClipEvaluator = {
  /** Asks for the values of `clips` at `at`; skipped when it equals the last request. */
  request: (request: EvaluateRequest) => void;
  dispose: () => void;
};

const sameRequest = (a: EvaluateRequest | null, b: EvaluateRequest) =>
  a !== null &&
  a.at === b.at &&
  a.revision === b.revision &&
  a.clips.length === b.clips.length &&
  a.clips.every((clip, i) => clip === b.clips[i]);

/**
 * Calls `evaluate` for every clip of a request and hands the values to `done`. One batch is in
 * flight at a time; requests that arrive meanwhile collapse into the newest one. A clip that fails
 * (deleted meanwhile) is left out.
 */
export function createClipEvaluator(
  evaluate: (clip: ClipId, at: Time) => Promise<ClipValues>,
  done: (values: ReadonlyMap<ClipId, ClipValues>, request: EvaluateRequest) => void,
): ClipEvaluator {
  let last: EvaluateRequest | null = null;
  let waiting: EvaluateRequest | null = null;
  let busy = false;
  let disposed = false;

  const run = (request: EvaluateRequest) => {
    busy = true;
    last = request;
    void Promise.all(
      request.clips.map((clip) =>
        evaluate(clip, request.at).then(
          (values) => [clip, values] as const,
          () => null,
        ),
      ),
    ).then((results) => {
      busy = false;
      if (disposed) return;
      done(new Map(results.filter((entry) => entry !== null)), request);
      const next = waiting;
      waiting = null;
      if (next && !sameRequest(last, next)) run(next);
    });
  };

  return {
    request(request) {
      if (disposed) return;
      if (busy) {
        waiting = request;
        return;
      }
      if (sameRequest(last, request)) return;
      run(request);
    },
    dispose() {
      disposed = true;
      waiting = null;
    },
  };
}
