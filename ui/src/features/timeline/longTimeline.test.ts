/** Long timelines (F3.49): looking only at the clips in view must not change what is drawn or hit. */
import { afterEach, describe, expect, it, vi } from "vitest";

import { projectState, S, track, clip } from "@/features/inspector/testProject";

import { clipRange } from "./clipRange";
import { MAX_FLICKS_PER_PIXEL, MIN_FLICKS_PER_PIXEL, trackTop, type Viewport } from "./geometry";
import { hitTest } from "./hitTest";
import { drawTimeline, type Scene } from "./renderer";
import { longProject, randomTracks, recordingContext, sceneOf, seeded, VIEWS } from "./testLongTimeline";
import { cutsOf } from "./transitions";

/** While `naive`, every clip of a track is looked at: the plain loops drawing and hit-testing had. */
const mode = vi.hoisted(() => ({ naive: false }));
vi.mock("./clipRange", async (importOriginal) => {
  const real = await importOriginal<typeof import("./clipRange")>();
  return {
    clipRange: (...args: Parameters<typeof real.clipRange>) =>
      mode.naive ? { first: 0, end: args[0].length } : real.clipRange(...args),
  };
});
afterEach(() => {
  mode.naive = false;
});

function naively<T>(run: () => T): T {
  mode.naive = true;
  try {
    return run();
  } finally {
    mode.naive = false;
  }
}

/** Every canvas call and every filmstrip tile and waveform asked for, in order. */
function drawLog(scene: Scene): string[] {
  const log: string[] = [];
  const { tiles, waveforms } = scene.products;
  drawTimeline(recordingContext(log), {
    ...scene,
    products: {
      tiles: { get: (item, tile) => (log.push(`tile ${item.id} ${tile}`), tiles.get(item, tile)) },
      waveforms: { get: (item, i) => (log.push(`wave ${item.id}`), waveforms.get(item, i)) },
    },
  });
  return log;
}

const WIDTH = 1500;
const media = longProject(500).project.media;

function randomViewport(random: () => number): Viewport {
  const zoom = random() ** 2;
  const flicksPerPixel = MIN_FLICKS_PER_PIXEL * (MAX_FLICKS_PER_PIXEL / MIN_FLICKS_PER_PIXEL) ** (zoom * 0.8);
  return { scroll: Math.round(random() * 65 * S), flicksPerPixel };
}

describe("culling", () => {
  it("draws random timelines exactly as a loop over every clip does", () => {
    const random = seeded(1);
    for (let round = 0; round < 150; round++) {
      const tracks = randomTracks(random);
      // Out of order or overlapping lists never come from Rust, but must still draw in full.
      if (round % 10 === 0) tracks.forEach((t) => t.clips.reverse());
      if (round % 10 === 1)
        tracks.forEach((t) => t.clips.forEach((c, i) => i % 7 === 0 && (c.duration *= 9)));
      const state = projectState(tracks);
      state.project.media = media;
      const viewport = randomViewport(random);
      // An edge of a clip exactly on an edge of the view.
      const edge = tracks[0]?.clips[3];
      if (edge && round % 3 === 0) viewport.scroll = edge.start + (round % 2) * edge.duration;
      const cut = tracks.flatMap((t) => t.clips).find((c) => c.transition)?.id ?? null;
      const scene = sceneOf(state, { viewport, cut, width: WIDTH });
      expect(drawLog(scene)).toEqual(naively(() => drawLog(scene)));
    }
  });

  it("draws the long project exactly as a loop over every clip does", () => {
    for (const viewport of Object.values(VIEWS)) {
      const scene = sceneOf(longProject(500), { viewport });
      const log = drawLog(scene);
      expect(log.length).toBeGreaterThan(100);
      expect(log).toEqual(naively(() => drawLog(scene)));
    }
  });

  it("hits what a loop over every clip hits", () => {
    const random = seeded(2);
    let clips = 0;
    for (let round = 0; round < 150; round++) {
      const tracks = randomTracks(random);
      if (round % 10 === 0) tracks.forEach((t) => t.clips.reverse());
      const viewport = randomViewport(random);
      tracks.forEach((t, index) => {
        const y = trackTop(index) + 20;
        // Random points, and the edges of the clips, where two clips share a pixel.
        const points = Array.from({ length: 20 }, () => random() * WIDTH);
        for (const c of t.clips.slice(0, 10))
          points.push((c.start + c.duration - viewport.scroll) / viewport.flicksPerPixel);
        for (const x of points) {
          const hit = hitTest(x, y, tracks, viewport);
          if (hit.kind === "clip") clips++;
          expect(hit).toEqual(naively(() => hitTest(x, y, tracks, viewport)));
        }
      });
    }
    expect(clips).toBeGreaterThan(500);
  });
});

describe("clipRange", () => {
  const clips = [
    { start: 0, duration: 10 },
    { start: 10, duration: 5 },
    { start: 30, duration: 10 },
  ];

  it("covers the clips that touch the span, edges included", () => {
    expect(clipRange(clips, 11, 12)).toEqual({ first: 1, end: 2 });
    expect(clipRange(clips, 10, 30)).toEqual({ first: 0, end: 3 });
    expect(clipRange(clips, 16, 29)).toEqual({ first: 2, end: 2 });
    expect(clipRange(clips, 41, 99)).toEqual({ first: 3, end: 3 });
    expect(clipRange([], 0, 1)).toEqual({ first: 0, end: 0 });
  });

  it("gives the whole of a list that is not in order", () => {
    expect(clipRange([...clips].reverse(), 11, 12)).toEqual({ first: 0, end: 3 });
    expect(clipRange([{ start: 0, duration: 50 }, ...clips.slice(1)], 41, 45)).toEqual({ first: 0, end: 3 });
  });
});

describe("cutsOf", () => {
  const clips = [clip("a"), clip("b", { start: 2 * S }), clip("c", { start: 5 * S })];

  it("is worked out once per clip list", () => {
    const lane = track("v", "video", clips);
    const cuts = cutsOf(lane, 0);
    expect(cuts).toEqual([{ track: 0, left: clips[0], right: clips[1], time: 2 * S }]);
    expect(cutsOf({ ...lane, locked: true }, 0)).toBe(cuts);
  });

  it("follows a moved track and a new list, and has none off video tracks", () => {
    expect(cutsOf(track("v", "video", clips), 0)[0]?.track).toBe(0);
    expect(cutsOf(track("v", "video", clips), 3)[0]?.track).toBe(3);
    expect(cutsOf(track("v", "video", clips.slice(1)), 3)).toEqual([]);
    expect(cutsOf(track("v", "audio", clips), 3)).toEqual([]);
  });
});
