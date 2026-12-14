import { describe, expect, it } from "vitest";

import { FLICKS_PER_SECOND } from "@/lib/time";

import { TRACK_HEIGHT, trackTop } from "./geometry";
import {
  volumeDragGain,
  volumeLineHit,
  volumeReadoutText,
  volumeSpan,
  type VolumeTrack,
  volumeY,
} from "./volumeLine";

const S = FLICKS_PER_SECOND;
// 1 px = 1/100 s: a 1 s clip is 100 px wide.
const viewport = { scroll: 0, flicksPerPixel: S / 100 };
const audio = (value: number, keyframes: { time: number; value: number }[] = []) => ({
  volume: { value, keyframes: keyframes.map((k) => ({ ...k, interpolation: "linear" as const })) },
  fadeIn: 0,
  fadeOut: 0,
});

const tracks = [
  {
    id: "v",
    kind: "video",
    locked: false,
    clips: [
      { id: "silent", start: 0, duration: S, audio: null },
      { id: "sound", start: S, duration: S, audio: audio(1) },
    ],
  },
  {
    id: "a",
    kind: "audio",
    locked: false,
    clips: [
      { id: "music", start: 0, duration: 2 * S, audio: audio(2) },
      { id: "keyed", start: 2 * S, duration: S, audio: audio(1, [{ time: 0, value: 0.5 }]) },
    ],
  },
  { id: "l", kind: "audio", locked: true, clips: [{ id: "held", start: 0, duration: S, audio: audio(1) }] },
] as unknown as VolumeTrack[];

const span = (index: number) => volumeSpan(trackTop(index), TRACK_HEIGHT);

describe("volume line geometry", () => {
  it("puts 0 % at the bottom, the maximum at the top and 100 % a quarter up (the slider's scale)", () => {
    const s = span(0);
    expect(volumeY(0, s)).toBe(s.bottom);
    expect(volumeY(4, s)).toBe(s.top);
    expect(volumeY(1, s)).toBeCloseTo(s.bottom - (s.bottom - s.top) / 4);
    // Out-of-range gains stay on the clip.
    expect(volumeY(9, s)).toBe(s.top);
  });

  it("stays inside the clip body", () => {
    const s = span(1);
    expect(s.top).toBeGreaterThan(trackTop(1));
    expect(s.bottom).toBeLessThan(trackTop(1) + TRACK_HEIGHT);
  });
});

describe("volumeDragGain", () => {
  const height = 100;
  it("is relative to the press: up is louder, down quieter, the whole height is 400 %", () => {
    expect(volumeDragGain(1, 0, height, false)).toBe(1);
    expect(volumeDragGain(1, -25, height, false)).toBeCloseTo(2);
    expect(volumeDragGain(2, 25, height, false)).toBeCloseTo(1);
    expect(volumeDragGain(1, 10, height, false)).toBeCloseTo(0.6);
  });

  it("clamps to 0 ..= 400 %", () => {
    expect(volumeDragGain(1, 500, height, false)).toBe(0);
    expect(volumeDragGain(1, -500, height, false)).toBe(4);
  });

  it("snaps to 100 % near it, as the slider does", () => {
    expect(volumeDragGain(1.1, 2, height, false)).toBe(1);
  });

  it("moves a tenth as fast with Shift, without the detent", () => {
    expect(volumeDragGain(1, -10, height, true)).toBeCloseTo(1.04);
    expect(volumeDragGain(1, 2, height, true)).toBeCloseTo(0.992);
  });

  it("keeps the value for an empty span", () => {
    expect(volumeDragGain(1.5, 10, 0, false)).toBe(1.5);
  });
});

describe("volumeLineHit", () => {
  const lineY = (index: number, gain: number) => volumeY(gain, span(index));

  it("finds the line of a clip with sound within a few px", () => {
    const hit = volumeLineHit(100, lineY(1, 2) + 3, tracks, viewport, TRACK_HEIGHT);
    expect(hit).toMatchObject({ clip: "music", track: 1, gain: 2, locked: false });
    expect(volumeLineHit(150, lineY(0, 1), tracks, viewport, TRACK_HEIGHT)).toMatchObject({ clip: "sound" });
  });

  it("misses away from the line, on clips without sound and on the trim zones", () => {
    expect(volumeLineHit(100, lineY(1, 2) + 8, tracks, viewport, TRACK_HEIGHT)).toBeNull();
    expect(volumeLineHit(50, lineY(0, 1), tracks, viewport, TRACK_HEIGHT)).toBeNull();
    expect(volumeLineHit(2, lineY(1, 2), tracks, viewport, TRACK_HEIGHT)).toBeNull();
    expect(volumeLineHit(198, lineY(1, 2), tracks, viewport, TRACK_HEIGHT)).toBeNull();
    expect(volumeLineHit(100, 5, tracks, viewport, TRACK_HEIGHT)).toBeNull();
  });

  it("marks lines on locked tracks and keyframed volumes as not draggable", () => {
    expect(volumeLineHit(50, lineY(2, 1), tracks, viewport, TRACK_HEIGHT)).toMatchObject({
      clip: "held",
      locked: true,
    });
    expect(volumeLineHit(250, lineY(1, 1), tracks, viewport, TRACK_HEIGHT)).toMatchObject({
      clip: "keyed",
      locked: true,
    });
  });
});

describe("volumeReadoutText", () => {
  it("shows percent and dB", () => {
    expect(volumeReadoutText(1)).toBe("100 % · 0.0 dB");
    expect(volumeReadoutText(2)).toBe("200 % · +6.0 dB");
    expect(volumeReadoutText(0)).toBe("0 % · −∞ dB");
  });
});
