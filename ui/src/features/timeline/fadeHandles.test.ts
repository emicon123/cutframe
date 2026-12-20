import { describe, expect, it } from "vitest";

import { FLICKS_PER_SECOND } from "@/lib/time";

import {
  FADE_HANDLE_SIZE,
  fadeDragValue,
  fadeHandleHit,
  fadeHandleX,
  type FadeClip,
  fadeReadoutText,
  MIN_FADE_TRACK_HEIGHT,
} from "./fadeHandles";
import { TRACK_HEIGHT, trackTop } from "./geometry";
import { hitTest } from "./hitTest";
import type { VolumeTrack } from "./volumeLine";

const S = FLICKS_PER_SECOND;
// 1 px = 1/100 s.
const viewport = { scroll: 0, flicksPerPixel: S / 100 };
const audio = (fadeIn: number, fadeOut: number) => ({ volume: { value: 1 }, fadeIn, fadeOut });

const tracks = [
  {
    id: "a",
    kind: "audio",
    locked: false,
    clips: [
      { id: "song", start: S, duration: 3 * S, audio: audio(S / 2, S) },
      { id: "short", start: 5 * S, duration: S / 20, audio: audio(0, 0) },
      { id: "silent", start: 6 * S, duration: S, audio: null },
    ],
  },
  {
    id: "l",
    kind: "audio",
    locked: true,
    clips: [{ id: "held", start: 0, duration: S, audio: audio(0, 0) }],
  },
] as unknown as VolumeTrack[];
const band = (index: number) => trackTop(index) + 6;
const song = tracks[0]?.clips[0];

describe("fadeHandleX", () => {
  it("puts the knee at start + fadeIn and end − fadeOut", () => {
    if (!song) throw new Error("fixture");
    expect(fadeHandleX(song, "in", viewport)).toEqual({ knee: 150, handle: 150 });
    expect(fadeHandleX(song, "out", viewport)).toEqual({ knee: 300, handle: 300 });
  });

  it("keeps a handle with no fade fully on the clip", () => {
    const clip = { id: "c", start: 0, duration: S, audio: audio(0, 0) } as unknown as FadeClip;
    expect(fadeHandleX(clip, "in", viewport)).toEqual({ knee: 0, handle: FADE_HANDLE_SIZE / 2 });
    expect(fadeHandleX(clip, "out", viewport)).toEqual({ knee: 100, handle: 100 - FADE_HANDLE_SIZE / 2 });
  });
});

describe("fadeHandleHit", () => {
  it("grabs a handle in the top band of the body, with the fade and its limit", () => {
    expect(fadeHandleHit(152, band(0), tracks, viewport, TRACK_HEIGHT)).toEqual({
      clip: "song",
      track: 0,
      edge: "in",
      fade: S / 2,
      maxFade: 2 * S,
    });
    expect(fadeHandleHit(298, band(0), tracks, viewport, TRACK_HEIGHT)).toEqual({
      clip: "song",
      track: 0,
      edge: "out",
      fade: S,
      maxFade: 2.5 * S,
    });
  });

  it("wins over the trim zone at the clip's edge, in the top band only", () => {
    const corner = { ...song, id: "corner", start: 0, audio: audio(0, 0) };
    const edgeTracks = [
      { id: "a", kind: "audio", locked: false, clips: [corner] },
    ] as unknown as VolumeTrack[];
    expect(hitTest(2, band(0), edgeTracks, viewport)).toMatchObject({ zone: "start" });
    expect(fadeHandleHit(2, band(0), edgeTracks, viewport, TRACK_HEIGHT)).toMatchObject({ edge: "in" });
    // Lower down the edge is the trim zone again.
    expect(fadeHandleHit(2, trackTop(0) + TRACK_HEIGHT / 2, edgeTracks, viewport, TRACK_HEIGHT)).toBeNull();
  });

  it("misses away from handles, on silent clips, tiny clips, locked tracks and low lanes", () => {
    expect(fadeHandleHit(220, band(0), tracks, viewport, TRACK_HEIGHT)).toBeNull();
    expect(fadeHandleHit(603, band(0), tracks, viewport, TRACK_HEIGHT)).toBeNull();
    expect(fadeHandleHit(505, band(0), tracks, viewport, TRACK_HEIGHT)).toBeNull();
    expect(fadeHandleHit(3, band(1), tracks, viewport, TRACK_HEIGHT)).toBeNull();
    const low = MIN_FADE_TRACK_HEIGHT - 1;
    expect(fadeHandleHit(150, trackTop(0, low) + 5, tracks, viewport, low)).toBeNull();
  });
});

describe("fadeDragValue", () => {
  const frame = S / 25;

  it("moves by the drag on whole frames", () => {
    // 1.23 s from 0 rounds to the 25 fps frame at 1.24 s.
    expect(fadeDragValue(0, 123, S / 100, frame, false, 10 * S)).toBe(1.24 * S);
  });

  it("does not snap to frames with Shift", () => {
    expect(fadeDragValue(0, 123, S / 100, frame, true, 10 * S)).toBe(1.23 * S);
  });

  it("clamps to 0 ..= the room the other fade leaves", () => {
    expect(fadeDragValue(S, -500, S / 100, frame, false, 2 * S)).toBe(0);
    expect(fadeDragValue(S, 500, S / 100, frame, false, 2 * S)).toBe(2 * S);
  });
});

describe("fadeReadoutText", () => {
  it("names the fade and its length in seconds", () => {
    expect(fadeReadoutText("in", 1.2 * S)).toBe("Fade in 1.2 s");
    expect(fadeReadoutText("out", 0)).toBe("Fade out 0.0 s");
  });
});
