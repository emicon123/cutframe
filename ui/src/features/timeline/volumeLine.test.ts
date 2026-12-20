import { describe, expect, it } from "vitest";

import { FLICKS_PER_SECOND } from "@/lib/time";

import { TRACK_HEIGHT, trackTop } from "./geometry";
import {
  drawnGainAt,
  volumeDragGain,
  volumeLineHit,
  volumePath,
  volumePointDrag,
  volumePointHit,
  volumeReadoutText,
  volumeSpan,
  volumeToggleTime,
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

  it("marks lines on locked tracks as locked and keyframed volumes as animated", () => {
    expect(volumeLineHit(50, lineY(2, 1), tracks, viewport, TRACK_HEIGHT)).toMatchObject({
      clip: "held",
      locked: true,
    });
    // A keyframed line is found where its curve is drawn (at the keyframe's 50 %), not the static 100 %.
    expect(volumeLineHit(250, lineY(1, 1), tracks, viewport, TRACK_HEIGHT)).toBeNull();
    expect(volumeLineHit(250, lineY(1, 0.5), tracks, viewport, TRACK_HEIGHT)).toMatchObject({
      clip: "keyed",
      locked: false,
      animated: true,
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

/** A clip with sound whose volume has `keys` (gain, easing) at clip-local seconds. */
const curveClip = (keys: { at: number; gain: number; easing: unknown }[], duration = 4 * S) => ({
  id: "c",
  start: 0,
  duration,
  audio: {
    volume: { value: 1, keyframes: keys.map((k) => ({ time: k.at * S, value: k.gain, easing: k.easing })) },
    fadeIn: 0,
    fadeOut: 0,
  },
});
type CurveClip = Parameters<typeof volumePath>[0];
const curve = (keys: { at: number; gain: number; easing: unknown }[]) =>
  curveClip(keys) as unknown as CurveClip;

describe("volumePath", () => {
  const s = span(0);
  const fpp = S / 100;

  it("draws a static volume as one straight line over the clip", () => {
    const clip = { id: "c", start: 0, duration: 2 * S, audio: audio(2) } as unknown as CurveClip;
    expect(volumePath(clip, 10, s, fpp)).toEqual({
      x: 10,
      y: volumeY(2, s),
      ops: [{ kind: "line", x: 210, y: volumeY(2, s) }],
    });
  });

  it("holds before the first and after the last point; linear is a line, hold a step", () => {
    const path = volumePath(
      curve([
        { at: 1, gain: 1, easing: "linear" },
        { at: 2, gain: 2, easing: "hold" },
        { at: 3, gain: 0.5, easing: "linear" },
      ]),
      0,
      s,
      fpp,
    );
    expect(path.x).toBe(0);
    expect(path.y).toBe(volumeY(1, s));
    expect(path.ops).toEqual([
      { kind: "line", x: 100, y: volumeY(1, s) },
      { kind: "line", x: 200, y: volumeY(2, s) },
      { kind: "line", x: 300, y: volumeY(2, s) },
      { kind: "line", x: 300, y: volumeY(0.5, s) },
      { kind: "line", x: 400, y: volumeY(0.5, s) },
    ]);
  });

  it("draws named and custom easings as Béziers through the segment box", () => {
    const path = volumePath(
      curve([
        { at: 0, gain: 1, easing: "easeIn" },
        { at: 1, gain: 3, easing: { bezier: { x1: 0.2, y1: 0.1, x2: 0.3, y2: 0.9 } } },
        { at: 2, gain: 1, easing: "linear" },
      ]),
      0,
      s,
      fpp,
    );
    const y1 = volumeY(1, s);
    const y3 = volumeY(3, s);
    expect(path.ops[1]).toEqual({ kind: "bezier", c1x: 42, c1y: y1, c2x: 100, c2y: y3, x: 100, y: y3 });
    const custom = path.ops[2];
    expect(custom).toMatchObject({ kind: "bezier", c1x: 120, c2x: 130, x: 200, y: y1 });
    if (custom?.kind !== "bezier") return;
    expect(custom.c1y).toBeCloseTo(y3 + 0.1 * (y1 - y3));
    expect(custom.c2y).toBeCloseTo(y3 + 0.9 * (y1 - y3));
  });
});

describe("drawnGainAt", () => {
  it("follows the drawn curve: held outside, linear, hold and eased segments", () => {
    const clip = curve([
      { at: 1, gain: 1, easing: "linear" },
      { at: 2, gain: 2, easing: "hold" },
      { at: 3, gain: 0.5, easing: "easeInOut" },
      { at: 4, gain: 1.5, easing: "linear" },
    ]);
    expect(drawnGainAt(clip, 0)).toBe(1);
    expect(drawnGainAt(clip, 1.5 * S)).toBeCloseTo(1.5);
    expect(drawnGainAt(clip, 2.9 * S)).toBe(2);
    // ease-in-out is symmetric: halfway in time is halfway in value.
    expect(drawnGainAt(clip, 3.5 * S)).toBeCloseTo(1, 3);
    expect(drawnGainAt(clip, 3.1 * S)).toBeLessThan(0.6);
    expect(drawnGainAt(clip, 5 * S)).toBe(1.5);
  });

  it("is the static volume without keyframes", () => {
    expect(
      drawnGainAt({ id: "c", start: 0, duration: S, audio: audio(0.7) } as unknown as CurveClip, S / 2),
    ).toBe(0.7);
  });
});

describe("volume points", () => {
  const pointTracks = [
    {
      id: "a",
      kind: "audio",
      locked: false,
      clips: [
        {
          ...curveClip([
            { at: 0, gain: 1, easing: "linear" },
            { at: 1, gain: 2, easing: "linear" },
          ]),
          start: S,
        },
      ],
    },
  ] as unknown as VolumeTrack[];
  const s = span(0);

  it("finds the nearest point within reach, also at the clip's edge", () => {
    expect(volumePointHit(102, volumeY(1, s) + 2, pointTracks, viewport, TRACK_HEIGHT)).toMatchObject({
      clip: "c",
      key: 0,
      gain: 1,
      start: S,
      duration: 4 * S,
      locked: false,
    });
    expect(volumePointHit(199, volumeY(2, s), pointTracks, viewport, TRACK_HEIGHT)).toMatchObject({
      key: S,
      gain: 2,
    });
    expect(volumePointHit(150, volumeY(1.5, s), pointTracks, viewport, TRACK_HEIGHT)).toBeNull();
    expect(volumePointHit(200, volumeY(2, s) + 10, pointTracks, viewport, TRACK_HEIGHT)).toBeNull();
  });

  it("toggles at the clicked point's time, else at the nearest frame inside the clip", () => {
    const clip = { start: S, duration: 2 * S };
    expect(volumeToggleTime(120, clip, S / 2, viewport, S / 25)).toBe(1.5 * S);
    // 1.23 s rounds to the 25 fps frame at 1.24 s.
    expect(volumeToggleTime(123, clip, null, viewport, S / 25)).toBe(1.24 * S);
    expect(volumeToggleTime(400, clip, null, viewport, S / 25)).toBe(3 * S);
    expect(volumeToggleTime(50, clip, null, viewport, S / 25)).toBe(S);
  });

  it("drags time on whole frames inside the clip and value like the line", () => {
    const point = { key: S, span: { top: 0, bottom: 100 }, start: S / 2, duration: 2 * S };
    const ctx = { flicksPerPixel: S / 100, frame: S / 10, snapping: false, targets: [] };
    // 33 px right: 1.33 s local = 1.83 s on the timeline, rounded to 1.8 s → 1.3 s local.
    expect(volumePointDrag(point, { gain: 1, dy: -25, fine: false }, 33, ctx)).toEqual({
      time: 1.3 * S,
      value: 2,
      snap: null,
    });
    expect(volumePointDrag(point, { gain: 1, dy: 0, fine: false }, 500, ctx).time).toBe(2 * S);
    expect(volumePointDrag(point, { gain: 1, dy: 0, fine: false }, -500, ctx).time).toBe(0);
  });

  it("snaps the time to targets within 8 px, and shows the snap line on the timeline", () => {
    const point = { key: S, span: { top: 0, bottom: 100 }, start: S / 2, duration: 2 * S };
    const ctx = { flicksPerPixel: S / 100, frame: S / 100, snapping: true, targets: [1.5 * S] };
    expect(volumePointDrag(point, { gain: 1, dy: 0, fine: false }, 45, ctx)).toMatchObject({
      time: 1.5 * S,
      snap: 2 * S,
    });
    expect(volumePointDrag(point, { gain: 1, dy: 0, fine: false }, 30, ctx)).toMatchObject({
      time: 1.3 * S,
      snap: null,
    });
  });
});
