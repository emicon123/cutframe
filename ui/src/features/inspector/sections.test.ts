import { describe, expect, it } from "vitest";

import { SECTIONS } from "./registry";
import { inspectorItems, shared, visibleSections } from "./sections";
import { audio, clip, projectState, S, track, visual } from "./testProject";

const songSource = { kind: "media", media: "a", sourceIn: 0, speed: 100, reverse: false } as const;
const loopingSource = {
  kind: "media",
  media: "v",
  sourceIn: 0,
  speed: 100,
  reverse: false,
  loopLen: S,
} as const;
const shapeSource = {
  kind: "shape",
  style: {
    kind: "rectangle",
    size: { x: 0.4, y: 0.25 },
    cornerRadius: 0,
    fill: "#ffffffff",
    stroke: null,
  },
} as const;

const { project } = projectState([
  track("main", "video", [
    clip("video", { link: "l1", audio: null }),
    clip("image", {
      start: 2 * S,
      audio: null,
      source: { kind: "media", media: "img", sourceIn: 0, speed: 100, reverse: false },
    }),
    clip("color", { start: 4 * S, audio: null, source: { kind: "color", color: "#ff0000ff" } }),
    clip("freeze", { start: 6 * S, audio: null, source: { kind: "freeze", media: "v", sourceTime: S } }),
    clip("sounding", { start: 8 * S }),
    clip("shape", { start: 10 * S, audio: null, source: shapeSource }),
    clip("sticker", { start: 12 * S, audio: null, source: loopingSource }),
  ]),
  track("music", "audio", [
    clip("detached", {
      link: "l1",
      source: { kind: "media", media: "v", sourceIn: 0, speed: 200, reverse: false },
    }),
    clip("song", {
      start: 4 * S,
      source: { kind: "media", media: "a", sourceIn: 0, speed: 100, reverse: false },
    }),
  ]),
]);

const ids = (selected: string[]) =>
  visibleSections(SECTIONS, inspectorItems(project, selected)).map(({ section, targets }) => [
    section.id,
    targets.map((item) => item.clip.id),
  ]);

describe("inspectorItems", () => {
  it("lists the selected clips in timeline order with their track and media", () => {
    const items = inspectorItems(project, ["song", "video", "color"]);
    expect(items.map((item) => [item.clip.id, item.track.id, item.media?.id ?? null])).toEqual([
      ["video", "main", "v"],
      ["color", "main", null],
      ["song", "music", "a"],
    ]);
  });
});

describe("visibleSections", () => {
  it("shows Audio and Speed for a sounding video clip, Duration for stills", () => {
    expect(ids(["sounding"])).toEqual([
      ["audio", ["sounding"]],
      ["audioEffects", ["sounding"]],
      ["beats", ["sounding"]],
      ["keyframes", ["sounding"]],
      ["speed", ["sounding"]],
      ["clip", ["sounding"]],
    ]);
    expect(ids(["image"])).toEqual([
      ["duration", ["image"]],
      ["clip", ["image"]],
    ]);
    expect(ids(["color"])).toEqual([
      ["duration", ["color"]],
      ["clip", ["color"]],
    ]);
    expect(ids(["freeze"])).toEqual([
      ["duration", ["freeze"]],
      ["clip", ["freeze"]],
    ]);
  });

  it("treats a link group as one item: a video with its detached audio keeps Audio", () => {
    expect(ids(["video", "detached"])).toEqual([
      ["audio", ["detached"]],
      ["audioEffects", ["detached"]],
      ["beats", ["detached"]],
      ["keyframes", ["detached"]],
      ["speed", ["video", "detached"]],
      ["clip", ["video", "detached"]],
    ]);
  });

  it("shows Shape after Details for a shape and no Speed for a looping sticker (F2.75)", () => {
    expect(ids(["shape"])).toEqual([
      ["clip", ["shape"]],
      ["shape", ["shape"]],
    ]);
    expect(ids(["sticker"])).toEqual([["clip", ["sticker"]]]);
    expect(ids(["shape", "sticker"])).toEqual([]);
  });

  it("shows only the sections every selected item has in common", () => {
    expect(ids(["sounding", "song"])).toEqual([
      ["audio", ["sounding", "song"]],
      ["audioEffects", ["sounding", "song"]],
      ["speed", ["sounding", "song"]],
    ]);
    expect(ids(["sounding", "color"])).toEqual([]);
    expect(ids(["video", "detached", "song"])).toEqual([
      ["audio", ["detached", "song"]],
      ["audioEffects", ["detached", "song"]],
      ["speed", ["video", "detached", "song"]],
    ]);
  });

  it("shows a single-clip section only for one target", () => {
    expect(ids(["image", "color"])).toEqual([]);
  });

  it("is empty without a selection", () => {
    expect(visibleSections(SECTIONS, [])).toEqual([]);
  });

  it("lists Transform first for every clip that draws, colour cards included", () => {
    const { project: drawn } = projectState([
      track("main", "video", [
        clip("video", { visual: visual() }),
        clip("color", {
          start: 2 * S,
          audio: null,
          visual: visual(),
          source: { kind: "color", color: "#ff0000ff" },
        }),
      ]),
      track("music", "audio", [clip("song", { source: { ...songSource } })]),
    ]);
    const shown = (selected: string[]) =>
      visibleSections(SECTIONS, inspectorItems(drawn, selected)).map(({ section, targets }) => [
        section.id,
        targets.map((item) => item.clip.id),
      ]);
    expect(shown(["video"])).toEqual([
      ["transform", ["video"]],
      ["framing", ["video"]],
      ["animation", ["video"]],
      ["filter", ["video"]],
      ["adjust", ["video"]],
      ["effects", ["video"]],
      ["cutout", ["video"]],
      ["retouch", ["video"]],
      ["mask", ["video"]],
      ["chromaKey", ["video"]],
      ["audio", ["video"]],
      ["audioEffects", ["video"]],
      ["beats", ["video"]],
      ["keyframes", ["video"]],
      ["speed", ["video"]],
      ["motion", ["video"]],
      ["clip", ["video"]],
    ]);
    expect(shown(["video", "color"])).toEqual([
      ["transform", ["video", "color"]],
      ["animation", ["video", "color"]],
      ["filter", ["video", "color"]],
      ["adjust", ["video", "color"]],
      ["mask", ["video", "color"]],
      ["chromaKey", ["video", "color"]],
    ]);
    expect(shown(["song"]).map(([id]) => id)).not.toContain("transform");
  });
});

describe("shared", () => {
  it("reports the first value and whether the others differ", () => {
    const items = inspectorItems(project, ["sounding", "song"]);
    expect(shared(items, (item) => item.clip.duration, 0)).toEqual({ value: 2 * S, mixed: false });
    const louder = inspectorItems(
      projectState([
        track("t", "audio", [clip("x", { audio: audio({ fadeIn: S }) }), clip("y", { start: 5 * S })]),
      ]).project,
      ["x", "y"],
    );
    expect(shared(louder, (item) => item.clip.audio?.fadeIn, 0)).toEqual({ value: S, mixed: true });
    expect(shared([], (item) => item.clip.duration, 7)).toEqual({ value: 7, mixed: false });
  });
});
