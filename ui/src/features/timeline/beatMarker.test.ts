import { describe, expect, it } from "vitest";

import { FLICKS_PER_SECOND } from "@/lib/time";

import { beatOffset, beatTarget, type BeatTrack } from "./beatMarker";

const S = FLICKS_PER_SECOND;
const sound = { volume: { value: 1 } };

const tracks: BeatTrack[] = [
  { id: "title", kind: "text", locked: false, clips: [{ id: "t", start: 0, duration: 10 * S, audio: null }] },
  {
    id: "main",
    kind: "video",
    locked: false,
    clips: [
      { id: "silent", start: 0, duration: 2 * S, audio: null },
      { id: "vlog", start: 2 * S, duration: 8 * S, audio: sound },
    ],
  },
  {
    id: "sfx",
    kind: "audio",
    locked: true,
    clips: [{ id: "boom", start: 0, duration: 10 * S, audio: sound }],
  },
  {
    id: "music",
    kind: "audio",
    locked: false,
    clips: [{ id: "song", start: 3 * S, duration: 5 * S, audio: sound }],
  },
  {
    id: "music2",
    kind: "audio",
    locked: false,
    clips: [{ id: "song2", start: 0, duration: 10 * S, audio: sound }],
  },
];

describe("beatTarget", () => {
  it("prefers a selected clip with sound under the playhead", () => {
    expect(beatTarget(tracks, "main", ["vlog"], 4 * S)?.id).toBe("vlog");
  });

  it("else takes the topmost unlocked audio track's clip under the playhead", () => {
    expect(beatTarget(tracks, "main", [], 4 * S)?.id).toBe("song");
    expect(beatTarget(tracks, "main", ["silent"], 9 * S)?.id).toBe("song2");
  });

  it("else the main track's clip with sound", () => {
    const noMusic = tracks.slice(0, 3);
    expect(beatTarget(noMusic, "main", [], 4 * S)?.id).toBe("vlog");
    expect(beatTarget(noMusic, "main", [], S)).toBeNull();
  });

  it("skips clips on locked tracks, also selected ones", () => {
    expect(beatTarget(tracks.slice(0, 3), "main", ["boom"], S)).toBeNull();
  });

  it("treats a clip's end as outside it", () => {
    expect(beatTarget(tracks.slice(0, 4), "main", [], 8 * S)?.id).toBe("vlog");
  });
});

describe("beatOffset", () => {
  it("is the playhead's whole-flick offset into the clip", () => {
    expect(beatOffset({ start: 3 * S, duration: 5 * S }, 4.5 * S + 0.4)).toBe(1.5 * S);
    expect(beatOffset({ start: 3 * S, duration: 5 * S }, 2 * S)).toBe(0);
  });
});
