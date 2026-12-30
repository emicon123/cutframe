import { afterEach, beforeEach, expect, it } from "vitest";

import { mockCommands } from "@/bindings";
import { FLICKS_PER_SECOND as S } from "@/lib/time";
import { afterSeeks, applyTick, playheadStore } from "@/stores/playheadStore";

import { playMedia, playTimeline } from "./playRange";

let calls: string[];

const tick = (time: number, state: "playing" | "paused", media?: string): void =>
  applyTick({
    time: time * S,
    state,
    rate: state === "playing" ? 1 : 0,
    looping: false,
    droppedFrames: 0,
    seek: 9,
    target: media === undefined ? { kind: "timeline" } : { kind: "media", media },
  });

const started = async () => {
  await afterSeeks();
  await Promise.resolve();
};

beforeEach(() => {
  calls = [];
  playheadStore.setState(playheadStore.getInitialState(), true);
  mockCommands({
    seek: ({ time }) => (calls.push(`seek ${time / S}`), 1),
    setPlaybackTarget: () => (calls.push("target"), 1),
    togglePlayback: () => (calls.push("toggle"), null),
    pausePlayback: () => (calls.push("pause"), null),
  });
});

afterEach(() => tick(0, "paused"));

it("plays from the start and pauses once at the end", async () => {
  playTimeline(5 * S, 8 * S);
  await started();
  expect(calls).toEqual(["seek 5", "toggle"]);
  tick(5, "playing");
  tick(7.9, "playing");
  expect(calls).not.toContain("pause");
  tick(8, "playing");
  tick(8.02, "playing");
  expect(calls.filter((call) => call === "pause")).toHaveLength(1);
});

it("goes on without a second toggle when it plays already", async () => {
  tick(1, "playing");
  playTimeline(5 * S, 8 * S);
  await started();
  expect(calls).toEqual(["seek 5"]);
});

it("leaves playback alone after the user paused or went elsewhere", async () => {
  playTimeline(5 * S, 8 * S);
  await started();
  tick(5, "playing");
  tick(6, "paused");
  tick(8, "playing");
  playTimeline(5 * S, 8 * S);
  await started();
  tick(5, "playing");
  tick(30, "playing");
  tick(8, "playing");
  expect(calls).not.toContain("pause");
});

it("plays a part of a media item on its own", async () => {
  playMedia("v", 2 * S, 4 * S);
  await started();
  expect(calls).toEqual(["target", "seek 2", "toggle"]);
  // The first frame can start a little before the asked time.
  tick(1.98, "playing", "v");
  tick(4.01, "playing", "v");
  expect(calls.at(-1)).toBe("pause");
});
