import { describe, expect, it } from "vitest";

import type { Easing } from "@/bindings";
import { audio, clip, S, visual } from "@/features/inspector/testProject";

import {
  adjacentKeyframe,
  animatedTargets,
  animKeyOf,
  clipKeyframeToggle,
  clipKeyTimes,
  editAt,
  easingsOf,
  frameStart,
  keyframeToggle,
  localKeyTime,
  marksAt,
  refsForMarks,
  timelineKeyTimes,
  targetProperty,
} from "./keyframes";

/** One frame at 30 fps. */
const F = S / 30;

const key = <T>(time: number, value: T, easing: Easing = "linear") => ({ time, value, easing });

/** A 2 s clip at 1 s whose position has keyframes at 0 and 1 s (clip-local). */
const moving = clip("moving", {
  start: S,
  audio: null,
  visual: visual({
    position: {
      value: { x: 0, y: 0 },
      keyframes: [key(0, { x: 0, y: 0 }), key(S, { x: 0.5, y: 0 }, "easeIn")],
    },
  }),
});
const still = clip("still", { start: S, audio: null, visual: visual() });
const loud = clip("loud", {
  start: 0,
  audio: audio({ volume: { value: 1, keyframes: [key(10 * F, 0.5), key(20 * F, 1)] } }),
});

describe("localKeyTime (as Rust's keyframe_time)", () => {
  it("quantises the playhead down to its frame, relative to the clip start", () => {
    expect(frameStart(10 * F + 5, F)).toBe(10 * F);
    expect(localKeyTime(moving, S + 3 * F + 7, F)).toBe(3 * F);
    expect(localKeyTime(moving, S, F)).toBe(0);
    // The end is inside, as in Rust; outside is null.
    expect(localKeyTime(moving, 3 * S, F)).toBe(2 * S);
    expect(localKeyTime(moving, S - 1, F)).toBeNull();
    expect(localKeyTime(moving, 3 * S + 1, F)).toBeNull();
  });

  it("never lands before a clip that starts between frames", () => {
    expect(localKeyTime({ start: 10 * F + 3, duration: S }, 10 * F + 5, F)).toBe(0);
  });
});

describe("keyframeToggle (the diamond state)", () => {
  it("is static without keyframes and adds the first one on click", () => {
    const toggle = keyframeToggle([still], "position", 2 * S, F);
    expect(toggle).toMatchObject({ state: "static", animated: false, disabled: false, outside: false });
    expect(toggle.add).toEqual([{ clip: "still", target: { kind: "clip", property: "position" } }]);
    expect(toggle.remove).toEqual([]);
  });

  it("is between keyframes off a keyframe and on a keyframe at one", () => {
    expect(keyframeToggle([moving], "position", S + 10 * F, F).state).toBe("between");
    const on = keyframeToggle([moving], "position", 2 * S + 5, F);
    expect(on.state).toBe("on");
    expect(on.remove).toEqual([{ clip: "moving", target: { kind: "clip", property: "position" }, time: S }]);
    expect(on.add).toEqual([]);
  });

  it("is disabled and read-only outside an animated clip", () => {
    const toggle = keyframeToggle([moving], "position", 5 * S, F);
    expect(toggle).toMatchObject({ state: "between", disabled: true, outside: true });
    // A static property outside its clip only cannot toggle.
    expect(keyframeToggle([still], "opacity", 5 * S, F)).toMatchObject({ disabled: true, outside: false });
  });

  it("ignores clips without the property", () => {
    expect(keyframeToggle([loud], "position", F, F)).toMatchObject({ state: "static", disabled: true });
    expect(keyframeToggle([loud], "volume", 10 * F, F).state).toBe("on");
  });

  it("on a selection removes the keyframes there, else adds on every clip under the playhead", () => {
    const on = keyframeToggle([moving, still], "position", S, F);
    expect(on.state).toBe("on");
    expect(on.remove.map((ref) => ref.clip)).toEqual(["moving"]);
    expect(on.add).toEqual([]);
    const between = keyframeToggle([moving, still], "position", S + 4 * F, F);
    expect(between.state).toBe("between");
    expect(between.add.map((ref) => ref.clip)).toEqual(["moving", "still"]);
  });
});

describe("clipKeyframeToggle (Alt+K)", () => {
  it("adds to the animated properties of an animated clip", () => {
    const { add, remove } = clipKeyframeToggle([moving], S + 4 * F, F);
    expect(remove).toEqual([]);
    expect(add).toEqual([{ clip: "moving", target: { kind: "clip", property: "position" } }]);
  });

  it("adds the transform to a still clip and the volume to a sound-only clip", () => {
    expect(clipKeyframeToggle([still], S, F).add.map((ref) => targetProperty(ref.target))).toEqual([
      "position",
      "scale",
      "rotation",
      "opacity",
    ]);
    const song = clip("song", { audio: audio() });
    expect(clipKeyframeToggle([song], 0, F).add.map((ref) => targetProperty(ref.target))).toEqual(["volume"]);
  });

  it("removes every keyframe at the playhead instead when there is one", () => {
    const { add, remove } = clipKeyframeToggle([moving, still], 2 * S, F);
    expect(add).toEqual([]);
    expect(remove).toEqual([{ clip: "moving", target: { kind: "clip", property: "position" }, time: S }]);
  });
});

describe("edits of animated properties", () => {
  it("send the playhead as `at` only when the property is keyframed", () => {
    expect(editAt([moving], "position", 2 * S)).toBe(2 * S);
    expect(editAt([moving], "opacity", 2 * S)).toBeNull();
    expect(editAt([still, moving], "position", 2 * S)).toBe(2 * S);
  });

  it("maps every field value to the property it edits", () => {
    expect(animKeyOf("positionY")).toBe("position");
    expect(animKeyOf("scaleXKeepRatio")).toBe("scale");
    expect(animKeyOf("rotateBy")).toBe("rotation");
    expect(animKeyOf("cropBottom")).toBe("crop");
    expect(animKeyOf("volume")).toBe("volume");
    expect(animKeyOf("flipHorizontal")).toBeNull();
    expect(animKeyOf("fadeIn")).toBeNull();
  });
});

describe("keyframe navigation (F2.57)", () => {
  const times = timelineKeyTimes([moving, loud]);

  it("collects the keyframe times of the clips on the timeline", () => {
    expect(clipKeyTimes(moving)).toEqual([0, S]);
    expect(times).toEqual([10 * F, 20 * F, S, 2 * S]);
  });

  it("finds the previous and next keyframe of the playhead's frame", () => {
    expect(adjacentKeyframe(times, 15 * F, 1, F)).toBe(20 * F);
    expect(adjacentKeyframe(times, 15 * F, -1, F)).toBe(10 * F);
    // A keyframe in the playhead's frame is skipped both ways.
    expect(adjacentKeyframe(times, S + 3, 1, F)).toBe(2 * S);
    expect(adjacentKeyframe(times, S + 3, -1, F)).toBe(20 * F);
    expect(adjacentKeyframe(times, 10 * F, -1, F)).toBeNull();
    expect(adjacentKeyframe(times, 2 * S, 1, F)).toBeNull();
    expect(adjacentKeyframe([], 0, 1, F)).toBeNull();
  });
});

describe("keyframes by time", () => {
  it("expands marks to the keyframes of every property there", () => {
    const both = clip("both", {
      audio: null,
      visual: visual({
        position: { value: { x: 0, y: 0 }, keyframes: [key(0, { x: 0, y: 0 }, "hold")] },
        opacity: { value: 1, keyframes: [key(0, 1, "easeOut"), key(S, 0)] },
      }),
    });
    const refs = refsForMarks(
      [both, moving],
      [
        { clip: "both", time: 0 },
        { clip: "gone", time: 0 },
      ],
    );
    expect(refs.map((ref) => [ref.clip, targetProperty(ref.target), ref.time])).toEqual([
      ["both", "position", 0],
      ["both", "opacity", 0],
    ]);
    expect(easingsOf([both], refs)).toEqual(["hold", "easeOut"]);
    expect(marksAt([both, moving], S + 2, F)).toEqual([
      { clip: "both", time: S },
      { clip: "moving", time: 0 },
    ]);
    expect(animatedTargets([both, still]).map((ref) => targetProperty(ref.target))).toEqual([
      "position",
      "opacity",
    ]);
  });
});
