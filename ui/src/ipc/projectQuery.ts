/**
 * Answers Rust computes from the project (speech tracks, filler words, pauses) that must follow
 * every edit, without a call per `project-changed` of a drag.
 */
import { useEffect, useEffectEvent, useState } from "react";

import { useProjectStore } from "@/stores/projectStore";

import { logError } from "./errors";

export type Coalesced = {
  /** Asks for a run; asks while one is waiting or running add up to one more run. */
  trigger: () => void;
  /** Drops a waiting run and ignores later triggers. */
  stop: () => void;
};

/**
 * Runs `task` at most once per animation frame and never twice at a time, so its answers arrive
 * in order and the last one belongs to the last trigger.
 */
export function coalesced(task: () => Promise<void>): Coalesced {
  let frame: number | null = null;
  let running = false;
  let again = false;
  let stopped = false;

  const schedule = () => {
    frame ??= requestAnimationFrame(start);
  };
  const start = () => {
    frame = null;
    running = true;
    void task()
      .catch(logError)
      .finally(() => {
        running = false;
        if (again && !stopped) schedule();
        again = false;
      });
  };

  return {
    trigger() {
      if (stopped) return;
      if (running) again = true;
      else schedule();
    },
    stop() {
      stopped = true;
      if (frame !== null) cancelAnimationFrame(frame);
      frame = null;
    },
  };
}

/** Triggers `query` now and after every change of the project; returns the cleanup. */
export function followProject(query: Coalesced): () => void {
  query.trigger();
  const unsubscribe = useProjectStore.subscribe((s, previous) => {
    if (s.state?.project !== previous.state?.project) query.trigger();
  });
  return () => {
    unsubscribe();
    query.stop();
  };
}

/**
 * The answer of `query`, asked again after every project change and whenever `key` (what the
 * query depends on) changes. `null` until the first answer for `key`.
 */
export function useProjectQuery<T>(key: string, query: () => Promise<T>): T | null {
  const [answer, setAnswer] = useState<{ key: string; value: T } | null>(null);
  const ask = useEffectEvent(query);
  useEffect(() => {
    let live = true;
    const stop = followProject(
      coalesced(async () => {
        const value = await ask();
        if (live) setAnswer({ key, value });
      }),
    );
    return () => {
      live = false;
      stop();
    };
  }, [key]);
  return answer?.key === key ? answer.value : null;
}
