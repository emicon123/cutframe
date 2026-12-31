/**
 * Fixtures for the long-timeline tests (task 0700, F3.49; `docs/design/performance.md` §5): a
 * generated one-hour project, random small timelines, stub canvas contexts and a full `Scene`.
 */
import type {
  ClipSource_Serialize,
  ClipView_Serialize,
  MediaView_Serialize,
  TrackKind,
  TrackView_Serialize,
  TransitionView,
} from "@/bindings";
import { audio, clip, media, projectState, S, track, visual } from "@/features/inspector/testProject";
import { textSource } from "@/features/text/testStyle";
import { formatClipDuration } from "@/lib/time";
import type { ProjectState } from "@/stores/projectStore";

import { buildPeakLevels } from "./clipVisuals";
import type { ClipProducts, Scene, TimelineTheme } from "./renderer";

/** A small seeded generator (mulberry32): the same timeline on every run. */
export function seeded(seed: number): () => number {
  let a = seed;
  return () => {
    a = (a + 0x6d2b79f5) | 0;
    let x = Math.imul(a ^ (a >>> 15), 1 | a);
    x = (x + Math.imul(x ^ (x >>> 7), 61 | x)) ^ x;
    return ((x ^ (x >>> 14)) >>> 0) / 4294967296;
  };
}

function longMedia(count: number): MediaView_Serialize[] {
  return Array.from({ length: count }, (_, i) => ({
    ...media(`m${i}`, i % 5 === 4 ? "audio" : "video"),
    duration: 600 * S,
    audio: { channels: 2, sampleRate: 48000, codec: "aac", streamCount: 1 },
    filmstrip: i % 5 === 4 ? null : { frames: 600, framesPerTile: 32, interval: S, frameWidth: 171 },
    status: i % 17 === 16 ? "offline" : "online",
  }));
}

const transition = (duration: number, missing = false): TransitionView => ({
  effect: { id: "app.cutframe.dissolve", version: 1 },
  duration,
  params: {},
  missing,
});

/** `count` clips over `seconds` on one track, with gaps when `gaps`; 0.4 to 1.6 of the mean length. */
function fill(
  id: string,
  kind: TrackKind,
  count: number,
  seconds: number,
  random: () => number,
  gaps: boolean,
): TrackView_Serialize {
  const mean = (seconds * S) / count;
  const clips: ClipView_Serialize[] = [];
  let at = 0;
  for (let i = 0; i < count; i++) {
    const slot = Math.round(mean * (0.4 + 1.2 * random()));
    const duration = gaps && random() < 0.7 ? Math.max(1, Math.round(slot * random())) : slot;
    const item = kind === "audio" ? 4 + 5 * Math.floor(random() * 4) : Math.floor(random() * 20);
    const video: Extract<ClipSource_Serialize, { kind: "media" }> = {
      kind: "media",
      media: `m${item}`,
      sourceIn: Math.round(random() * 60 * S),
      speed: 100,
      reverse: random() < 0.05,
    };
    const animated = random() < 0.2;
    clips.push(
      clip(`${id}-${i}`, {
        name: `IMG_${i}.mp4`,
        start: at,
        duration,
        source: kind === "text" ? textSource(`Title ${i}`) : video,
        sourceEnd: kind === "text" ? null : video.sourceIn + duration,
        visual: kind === "audio" ? null : visual(),
        audio:
          kind === "text"
            ? null
            : audio({
                fadeIn: random() < 0.2 ? Math.round(duration / 5) : 0,
                volume: animated
                  ? {
                      value: 1,
                      keyframes: [
                        { time: 0, value: 0.5, easing: "linear" },
                        { time: Math.round(duration / 2), value: 1.5, easing: "linear" },
                      ],
                    }
                  : { value: 1 },
              }),
        link: random() < 0.2 ? `l${i}` : null,
        group: random() < 0.1 ? `g${i}` : null,
        handles:
          kind === "video" ? { before: Math.round(random() * S), after: Math.round(random() * S) } : null,
        transition:
          kind === "video" && random() < 0.25
            ? transition(Math.round(Math.min(slot, S) * random()) + 1, random() < 0.1)
            : null,
        markers:
          random() < 0.1
            ? [{ id: `k${i}`, time: Math.round(duration / 3), label: "", color: "#ff0000ff" }]
            : [],
      }),
    );
    at += slot;
  }
  return track(id, kind, clips);
}

/** An hour-long project of `clips` clips in the mix of the Rust benchmark: 60 % main, 20 % overlay, 12 % titles, 8 % audio. */
export function longProject(clips: number, revision = 1): ProjectState {
  const random = seeded(clips);
  const hour = 3600;
  const tracks = [
    fill("titles", "text", clips * 0.12, hour, random, true),
    fill("overlay", "video", clips * 0.2, hour, random, true),
    fill("main", "video", clips * 0.6, hour, random, false),
    fill("music", "audio", clips * 0.08, hour, random, true),
  ];
  const state = projectState(tracks, revision);
  return {
    ...state,
    project: { ...state.project, mainTrack: "main", duration: hour * S, media: longMedia(20) },
  };
}

/** Tracks of random kinds, sizes, gaps and transitions within a minute, including empty ones. */
export function randomTracks(random: () => number): TrackView_Serialize[] {
  const kinds: TrackKind[] = ["video", "audio", "text"];
  return Array.from({ length: 1 + Math.floor(random() * 4) }, (_, i) => {
    const kind = kinds[Math.floor(random() * kinds.length)] ?? "video";
    return fill(`t${i}`, kind, Math.floor(random() * 40), 60, random, random() < 0.5);
  });
}

const KIND_KEYS = new Set<string | symbol>(["clip", "clipBorder", "clipLabel"]);
const THEME = new Proxy({} as TimelineTheme, {
  get: (_, key) => (KIND_KEYS.has(key) ? THEME_CLIPS : `theme:${String(key)}`),
});
const THEME_CLIPS = { video: "video", audio: "audio", text: "text", caption: "caption", adjustment: "adj" };

/** Everything decoded: a tile for every filmstrip slot and a ten-minute waveform per media item. */
function readyProducts(): ClipProducts {
  const peaks = Int8Array.from({ length: 2 * 600 * 100 }, (_, i) => (i % 2 === 0 ? -(i % 90) : i % 90));
  const levels = buildPeakLevels(peaks, 100);
  const tile = {} as CanvasImageSource;
  return { tiles: { get: () => tile }, waveforms: { get: () => levels } };
}
const PRODUCTS = readyProducts();

/** A scene of `state` with every product loaded and a few clips selected. */
export function sceneOf(state: ProjectState, overrides: Partial<Scene> = {}): Scene {
  const { project } = state;
  return {
    width: 1500,
    height: 400,
    tracks: project.tracks,
    viewport: { scroll: 0, flicksPerPixel: S / 80 },
    playhead: 10 * S,
    theme: THEME,
    mainTrack: project.mainTrack,
    markers: [],
    offline: new Set(project.media.filter((item) => item.status === "offline").map((item) => item.id)),
    offlineLabel: "Offline",
    drop: null,
    selected: new Set(project.tracks.flatMap((t) => t.clips.slice(2, 4).map((c) => c.id))),
    gap: null,
    marquee: null,
    snapLine: null,
    durationText: formatClipDuration,
    media: new Map(project.media.map((item) => [item.id, item])),
    products: PRODUCTS,
    ...overrides,
  };
}

/** Zoomed in in the middle (about 19 s in view), and the whole hour. */
export const VIEWS = {
  zoomedIn: { scroll: 1800 * S, flicksPerPixel: S / 80 },
  wholeProject: { scroll: 0, flicksPerPixel: (3600 * S) / 1476 },
};

const METHODS = [
  ...[
    "arc",
    "beginPath",
    "bezierCurveTo",
    "clearRect",
    "clip",
    "closePath",
    "createLinearGradient",
    "drawImage",
  ],
  ...["fill", "fillRect", "fillText", "lineTo", "measureText", "moveTo", "rect", "restore", "roundRect"],
  ...["save", "setLineDash", "setTransform", "stroke", "strokeRect", "translate"],
];
const TEXT_METRICS = { width: 30 };
const GRADIENT = { addColorStop: () => undefined };

type StubMember = number | ((...args: unknown[]) => object | undefined);

function stubMembers(): Record<string, StubMember> {
  const results: Record<string, object> = { measureText: TEXT_METRICS, createLinearGradient: GRADIENT };
  const members: Record<string, StubMember> = { globalAlpha: 1 };
  for (const name of METHODS) {
    const result = results[name];
    members[name] = () => result;
  }
  return members;
}

/** A canvas context that does nothing, as cheaply as possible: for timings of our own code. */
export function stubContext(): CanvasRenderingContext2D {
  return stubMembers() as unknown as CanvasRenderingContext2D;
}

const logged = (value: unknown) => (typeof value === "object" ? "object" : JSON.stringify(value));

/** A canvas context that logs every call and property write, in order, into `log`. */
export function recordingContext(log: string[]): CanvasRenderingContext2D {
  return new Proxy(stubMembers(), {
    get(target, key) {
      const value = target[String(key)];
      if (typeof value !== "function") return value;
      return (...args: unknown[]) => {
        log.push(`${String(key)}(${args.map(logged).join()})`);
        return value(...args);
      };
    },
    set(target, key, value: StubMember) {
      target[String(key)] = value;
      log.push(`${String(key)}=${logged(value)}`);
      return true;
    },
  }) as unknown as CanvasRenderingContext2D;
}
