import { describe, expect, it } from "vitest";

import type { TrackedRegionView } from "@/bindings";
import { clip, S, track, visual } from "@/features/inspector/testProject";

import { candidateKey, followCandidates } from "./followCandidates";

const region = (id: string, number: number, name: string | null = null): TrackedRegionView => ({
  id,
  media: "v",
  kind: "object",
  number,
  name,
  start: 0,
  end: S,
});
const REGIONS = [region("r1", 1), region("r2", 2, "Ball"), region("r3", 3)];
const label = (object: string, source: string) => `${object} @ ${source}`;

const tracks = [
  track("main", "video", [
    clip("v1", { visual: visual(), trackedRegions: ["r1", "r2"] }),
    clip("v2", { start: 5 * S, visual: visual(), trackedRegions: ["r3"] }),
  ]),
  track("overlay", "video", [clip("pip", { start: S, visual: visual(), trackedRegions: ["r3"] })]),
  track("titles", "text", [clip("title", { start: S, duration: 2 * S, visual: visual() })]),
  track("sound", "audio", [clip("music", { trackedRegions: [] })]),
];

describe("followCandidates", () => {
  it("lists the regions of video clips on other tracks overlapping the follower", () => {
    expect(followCandidates(tracks, REGIONS, "title", label)).toEqual([
      { source: "v1", region: "r1", label: "Object 1 @ v1" },
      { source: "v1", region: "r2", label: "Ball @ v1" },
      { source: "pip", region: "r3", label: "Object 3 @ pip" },
    ]);
  });

  it("skips the follower's own track and clips outside its time", () => {
    // The picture-in-picture (1..3 s) overlaps v1 (0..2 s) only.
    expect(followCandidates(tracks, REGIONS, "pip", label).map(candidateKey)).toEqual(["v1|r1", "v1|r2"]);
  });

  it("gives nothing for a clip without a picture or an unknown clip", () => {
    expect(followCandidates(tracks, REGIONS, "music", label)).toEqual([]);
    expect(followCandidates(tracks, REGIONS, "gone", label)).toEqual([]);
  });
});
