/**
 * The shape of `window.__cutframeE2E` (ui/src/e2e/hooks.ts, VITE_E2E builds only) as the specs
 * use it, and the part of the project snapshot they read. Kept here instead of importing the UI
 * sources so the e2e package type-checks on its own; `version` guards against drift.
 */

export type DialogAnswer =
  | { kind: "open"; value: string | string[] | null }
  | { kind: "save"; value: string | null }
  | { kind: "ask"; value: boolean }
  | { kind: "confirm"; value: boolean }
  | { kind: "message"; value: string };
export type DialogRequest = {
  kind: DialogAnswer["kind"];
  options: unknown;
  answered: boolean;
};

export type Box = { x: number; y: number; width: number; height: number };
export type TrackBox = Box & { id: string; index: number; centerY: number };
export type ClipBox = Box & {
  id: string;
  track: string;
  trackIndex: number;
  start: number;
  duration: number;
  centerX: number;
  centerY: number;
  visible: boolean;
};

/** Time in flicks (1/705,600,000 s), as in the model and IPC. */
export const FLICKS_PER_SECOND = 705_600_000;

export type ClipSnapshot = {
  id: string;
  name: string;
  start: number;
  duration: number;
  source: { kind: string; [key: string]: unknown };
  visual: { [key: string]: unknown } | null;
  /** The effect chain (task 0730); absent while neutral. */
  audio?: {
    volume: unknown;
    fx?: { denoise?: number; noiseProfile?: number[]; voice?: { kind: string; amount: number } | null };
  } | null;
  /** The clip group (task 0640). */
  group?: string | null;
  /** The speed curve (task 0640); absent for a constant speed. */
  speedCurve?: { points: { speed: number }[] } | null;
  /** Filters, `adjust` and effects (task 0540). */
  effects?: {
    id: string;
    effect: { id: string; version: number };
    /** The eye toggle (task 0570); a disabled instance renders as if absent. */
    enabled?: boolean;
    params: { [key: string]: { value: unknown; keyframes?: { time: number; value: unknown }[] } };
  }[];
  /** In / out / combo motion presets (task 0580) and text reveals (task 0590). */
  animations?: {
    [slot in "in" | "out" | "combo"]?: { effect: { id: string; version: number }; duration: number };
  };
  /** Tracked regions of the clip's media inside its used part (task 0766). */
  trackedRegions?: string[];
  /** Objects taken out of the video (task 0940). */
  removals?: { id: string; region: string; number: number; shown: boolean; complete: boolean }[];
  /** The larger picture of its video (task 0980). */
  upscale?: { id: string; shown: boolean; complete: boolean } | null;
  /** The transition into the next clip (task 0550). */
  transition?: {
    effect: { id: string; version: number };
    duration: number;
    params: { [key: string]: unknown };
    missing: boolean;
  } | null;
};
export type TrackSnapshot = {
  id: string;
  kind: string;
  name: string;
  /** The mixer strip (task 0730). */
  audio?: { pan?: number; ducking?: unknown };
  clips: ClipSnapshot[];
};
export type MediaSnapshot = {
  id: string;
  kind: string;
  fileName: string;
  path: string;
  duration: number | null;
  displayWidth: number | null;
  displayHeight: number | null;
  hdr: unknown;
  status: string;
  /** A removed object (task 0940) or a larger picture (task 0980), not in the media panel. */
  patch?: boolean;
  /** An animated still (GIF, APNG, animated WebP) whose clips loop (F2.73). */
  animated?: boolean;
};
export type FrameRate = { num: number; den: number };
export type ProjectSnapshot = {
  revision: number;
  project: {
    id: string;
    name: string;
    settings: {
      width: number;
      height: number;
      frameRate: FrameRate;
      sampleRate: number;
    };
    duration: number;
    /** The rate most of the footage has, when it does not suit the project's (task 1003). */
    frameRateMismatch: FrameRate | null;
    mainTrack: string;
    /** The master true-peak limiter (audio-polish.md §3). */
    masterLimiter: boolean;
    masterVolume?: number;
    tracks: TrackSnapshot[];
    /** The open compound clips, outermost first (task 0640); empty on the main timeline. */
    openCompounds: { clip: string; name: string }[];
    media: MediaSnapshot[];
    /** Tracked objects (task 0766): media-time span of each, no samples. */
    trackedRegions?: {
      id: string;
      media: string;
      kind: string;
      number: number;
      name?: string | null;
      start: number;
      end: number;
    }[];
  };
  history: {
    canUndo: boolean;
    canRedo: boolean;
    entries: unknown[];
    current: number;
  };
  filePath: string | null;
  dirty: boolean;
};

/** A heavy part of the open timeline (flicks) in the render cache (task 0700). */
export type RenderCacheRange = { start: number; end: number; state: "needed" | "rendering" | "ready" };
/** `stale`: the timeline was edited after the revision the ranges were computed for. */
export type RenderCache = { projectRevision: number; stale: boolean; ranges: RenderCacheRange[] };

export type CutframeE2E = {
  version: 1;
  dialogs: {
    push(...answers: DialogAnswer[]): void;
    clear(): void;
    pending(): DialogAnswer[];
    requests(): DialogRequest[];
  };
  timeline: {
    canvas(): Box | null;
    viewport(): {
      scroll: number;
      flicksPerPixel: number;
      trackHeight: number;
    } | null;
    timeToX(time: number): number | null;
    xToTime(x: number): number | null;
    track(index: number): TrackBox | null;
    trackAtY(y: number): number | null;
    clips(): ClipBox[];
    clip(id: string): ClipBox | null;
  };
  snapshot(): ProjectSnapshot | null;
  playhead(): { time: number; state: "paused" | "playing"; rate: number };
  /** The paused preview's layout in preview-window pixels (physical, from the picture's top left). */
  preview(): {
    dpr: number;
    canvasRect: Box;
    region: { clip: string; origin: Point; u: Point; v: Point } | null;
    /** The same mapping for the clip whose mask or body box has its handles shown. */
    mask: { clip: string; origin: Point; u: Point; v: Point } | null;
    /** The face boxes drawn (task 0775): their corners in the same pixels. */
    faces: { region: string; corners: Point[] }[];
  };
  /** The strip on the ruler; `null` before the first view (task 0700). */
  renderCache(): RenderCache | null;
};

type Point = { x: number; y: number };

declare global {
  interface Window {
    __cutframeE2E?: CutframeE2E;
  }
}
