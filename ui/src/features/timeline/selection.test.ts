import { describe, expect, it } from "vitest";

import type { HitTrack } from "./hitTest";
import {
  allClips,
  clickSelection,
  clipsAtTime,
  clipsBeyond,
  cycleSelectionAtTime,
  pressSelection,
  pruneSelection,
  withCompanions,
  withLinked,
} from "./selection";

const tracks: HitTrack[] = [
  {
    id: "v",
    kind: "video",
    locked: false,
    clips: [
      { id: "v1", start: 0, duration: 10, link: "L" },
      { id: "v2", start: 10, duration: 10 },
    ],
  },
  { id: "a", kind: "audio", locked: true, clips: [{ id: "a1", start: 0, duration: 10, link: "L" }] },
];
const none = { ctrl: false, shift: false };

describe("withLinked", () => {
  it("adds linked members once, in timeline order", () => {
    expect(withLinked(tracks, ["a1", "v1"])).toEqual(["v1", "a1"]);
    expect(withLinked(tracks, ["v2"])).toEqual(["v2"]);
  });
});

/** g1 and g2 are grouped; g2's sound s2 is only linked; x is in another group. */
const grouped: HitTrack[] = [
  {
    id: "v",
    kind: "video",
    locked: false,
    clips: [
      { id: "g1", start: 0, duration: 10, group: "G" },
      { id: "free", start: 10, duration: 10 },
      { id: "g2", start: 20, duration: 10, group: "G", link: "L" },
    ],
  },
  {
    id: "a",
    kind: "audio",
    locked: false,
    clips: [
      { id: "s2", start: 20, duration: 10, link: "L" },
      { id: "x", start: 40, duration: 10, group: "H" },
    ],
  },
];

describe("withCompanions", () => {
  it("follows links and groups to a fixed point, from any member", () => {
    for (const id of ["g1", "g2", "s2"]) expect(withCompanions(grouped, [id])).toEqual(["g1", "g2", "s2"]);
    expect(withCompanions(grouped, ["free"])).toEqual(["free"]);
    expect(withCompanions(grouped, [])).toEqual([]);
  });

  it("is what clicks, presses, D and select beyond the playhead use", () => {
    const all = ["g1", "g2", "s2"];
    expect(clickSelection(grouped, ["free"], "g1", none)).toEqual(all);
    expect(clickSelection(grouped, [...all, "free"], "s2", { ctrl: true, shift: false })).toEqual(["free"]);
    expect(pressSelection(grouped, [], "g2", none)).toEqual(all);
    expect(cycleSelectionAtTime(grouped, [], 5)).toEqual(all);
    expect(clipsBeyond(grouped, [], 20, 1)).toEqual([...all, "x"]);
  });

  it("leaves groups out of link expansion, which trims use", () => {
    expect(withLinked(grouped, ["g2"])).toEqual(["g2", "s2"]);
  });
});

describe("clickSelection", () => {
  it("selects the clicked clip's group", () => {
    expect(clickSelection(tracks, ["v2"], "v1", none)).toEqual(["v1", "a1"]);
  });

  it("adds with Shift and toggles with Ctrl", () => {
    expect(clickSelection(tracks, ["v2"], "a1", { ctrl: false, shift: true })).toEqual(["v1", "v2", "a1"]);
    expect(clickSelection(tracks, ["v2"], "v1", { ctrl: true, shift: false })).toEqual(["v1", "v2", "a1"]);
    expect(clickSelection(tracks, ["v1", "v2", "a1"], "v1", { ctrl: true, shift: false })).toEqual(["v2"]);
  });
});

describe("pressSelection", () => {
  it("keeps a selection that contains the pressed clip, so the group can be dragged", () => {
    expect(pressSelection(tracks, ["v1", "v2", "a1"], "v2", none)).toEqual(["v1", "v2", "a1"]);
  });

  it("replaces or extends the selection with an unselected clip's group", () => {
    expect(pressSelection(tracks, ["v2"], "v1", none)).toEqual(["v1", "a1"]);
    expect(pressSelection(tracks, ["v2"], "v1", { ctrl: true, shift: false })).toEqual(["v1", "v2", "a1"]);
  });
});

describe("allClips", () => {
  it("selects every clip on unlocked tracks", () => {
    expect(allClips(tracks)).toEqual(["v1", "v2"]);
  });
});

describe("clipsAtTime", () => {
  it("lists the clips under the time on unlocked tracks, top to bottom", () => {
    expect(clipsAtTime(tracks, 5)).toEqual(["v1"]);
    expect(clipsAtTime(tracks, 10)).toEqual(["v2"]);
  });

  it("skips clips on locked tracks", () => {
    // a1 spans 0..10 but its track is locked.
    expect(clipsAtTime(tracks, 3)).toEqual(["v1"]);
  });

  it("is empty outside every clip", () => {
    expect(clipsAtTime(tracks, 50)).toEqual([]);
  });
});

describe("cycleSelectionAtTime", () => {
  const stacked: HitTrack[] = [
    { id: "v1", kind: "video", locked: false, clips: [{ id: "top", start: 0, duration: 10, link: "L" }] },
    { id: "v2", kind: "video", locked: false, clips: [{ id: "mid", start: 0, duration: 10 }] },
    { id: "a", kind: "audio", locked: false, clips: [{ id: "low", start: 0, duration: 10, link: "L" }] },
  ];

  it("returns nothing when no clip is under the time", () => {
    expect(cycleSelectionAtTime(tracks, [], 50)).toBeNull();
  });

  it("selects the first clip's link group, then walks down the stacked clips", () => {
    expect(cycleSelectionAtTime(stacked, [], 5)).toEqual(["top", "low"]);
    expect(cycleSelectionAtTime(stacked, ["top", "low"], 5)).toEqual(["mid"]);
  });

  it("wraps back to the start once every candidate is selected", () => {
    expect(cycleSelectionAtTime(stacked, ["top", "low", "mid"], 5)).toBeNull();
  });
});

describe("clipsBeyond", () => {
  it("adds the clips from the playhead forward or backward, with their links", () => {
    expect(clipsBeyond(tracks, [], 10, 1)).toEqual(["v2"]);
    expect(clipsBeyond(tracks, [], 10, -1)).toEqual(["v1", "a1"]);
    expect(clipsBeyond(tracks, [], 0, 1)).toEqual(["v1", "v2", "a1"]);
  });

  it("keeps the clips already selected", () => {
    expect(clipsBeyond(tracks, ["v2"], 10, 1)).toEqual(["v2"]);
    expect(clipsBeyond(tracks, ["v2"], 10, -1)).toEqual(["v1", "v2", "a1"]);
  });
});

describe("pruneSelection", () => {
  it("drops ids that no longer exist", () => {
    expect(pruneSelection(tracks, ["v2", "gone"])).toEqual(["v2"]);
  });

  it("returns the same array when nothing changed", () => {
    const selected = ["v1", "a1"];
    expect(pruneSelection(tracks, selected)).toBe(selected);
  });
});
