/** Project fixtures for the inspector tests. */
import type {
  AudioProps_Serialize,
  ClipView_Serialize,
  MediaKind,
  MediaView_Serialize,
  TrackKind,
  TrackView_Serialize,
  VisualProps_Serialize,
} from "@/bindings";
import { FLICKS_PER_SECOND } from "@/lib/time";
import type { ProjectState } from "@/stores/projectStore";

import { DEFAULT_VISUAL } from "./transformValues";

export const S = FLICKS_PER_SECOND;

export function audio(overrides: Partial<AudioProps_Serialize> = {}): AudioProps_Serialize {
  return {
    volume: { value: 1 },
    fadeIn: 0,
    fadeOut: 0,
    preservePitch: true,
    pan: 0,
    channels: "stereo",
    ...overrides,
  };
}

export function visual(overrides: Partial<VisualProps_Serialize> = {}): VisualProps_Serialize {
  return { ...DEFAULT_VISUAL, ...overrides };
}

/** A 2 s clip of video `v` at 1× with sound, unless overridden. */
export function clip(id: string, overrides: Partial<ClipView_Serialize> = {}): ClipView_Serialize {
  return {
    id,
    name: id,
    color: null,
    markers: [],
    effects: [],
    transition: null,
    handles: null,
    start: 0,
    duration: 2 * S,
    source: { kind: "media", media: "v", sourceIn: 0, speed: 100, reverse: false },
    link: null,
    group: null,
    visual: null,
    animations: {},
    audio: audio(),
    sourceDuration: 10 * S,
    sourceEnd: 2 * S,
    trackedRegions: [],
    motionCovered: false,
    upscale: null,
    removals: [],
    ...overrides,
  };
}

/** A track strip that changes nothing. */
export const NO_STRIP = {
  pan: 0,
  equalizer: { lowCut: 0, low: 0, lowMid: 0, mid: 0, highMid: 0, high: 0 },
  compressor: null,
  ducking: "trigger",
} as const satisfies TrackView_Serialize["audio"];

export function track(
  id: string,
  kind: TrackKind,
  clips: ClipView_Serialize[],
  locked = false,
): TrackView_Serialize {
  return { id, kind, name: id, muted: false, hidden: false, locked, volume: 1, audio: NO_STRIP, clips };
}

export function media(
  id: string,
  kind: MediaKind,
  size: [number, number] | null = kind === "audio" ? null : [1920, 1080],
): MediaView_Serialize {
  return {
    id,
    kind,
    fileName: `${id}.file`,
    path: `C:\\media\\${id}`,
    duration: kind === "image" ? null : 10 * S,
    displayWidth: size?.[0] ?? null,
    displayHeight: size?.[1] ?? null,
    frameRate: null,
    videoCodec: null,
    hdr: null,
    audio: null,
    animated: false,
    patch: false,
    upscale: null,
    status: "online",
    usedBy: 1,
    previewVersion: "1",
    filmstrip: null,
  };
}

export const MEDIA = [
  media("v", "video"),
  media("a", "audio"),
  media("img", "image"),
  media("tall", "image", [1080, 1920]),
];

export function projectState(tracks: TrackView_Serialize[], revision = 1): ProjectState {
  return {
    revision,
    project: {
      id: "p",
      name: "Trip",
      settings: { width: 1920, height: 1080, frameRate: { num: 30, den: 1 }, sampleRate: 48000 },
      duration: 10 * S,
      background: { kind: "color", color: "#000000ff" },
      mainTrack: tracks[0]?.id ?? "main",
      magnetic: true,
      markers: [],
      tracks,
      media: MEDIA,
      luts: [],
      trackedRegions: [],
      masterVolume: 1,
      masterLimiter: true,
      metadata: { title: "", description: "", hashtags: [], chapters: [], uploadText: "", issues: [] },
      openCompounds: [],
      frameRateMismatch: null,
    },
    history: { canUndo: false, canRedo: false, undoLabel: null, redoLabel: null, entries: [], current: 0 },
    filePath: null,
    dirty: false,
  };
}
