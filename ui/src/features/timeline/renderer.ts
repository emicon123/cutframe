/** Draws the timeline lanes, ruler, clips and playhead onto a canvas. No React in here. */
import type {
  ClipId,
  ClipView,
  Marker,
  MediaId,
  MediaView_Serialize,
  RenderCacheState,
  TimeRange,
  TrackId,
  TrackKind,
  TrackView,
} from "@/bindings";
import { fadeGain } from "@/features/audio/audioFx";
import { firstLine } from "@/features/text/textGesture";
import type { ShownRenderCache } from "@/stores/renderCacheStore";
import type { TimelineRange } from "@/stores/timelineViewStore";

import { drawCacheStrip } from "./cacheStrip";
import {
  clipSourceMap,
  drawClipWaveform,
  drawFilmstrip,
  type PeakLevels,
  type TileSource,
} from "./clipVisuals";
import { clipRange } from "./clipRange";
import { drawCutRanges } from "./cutRanges";
import type { DropPreview } from "./drop";
import { normalizeRect, type Rect } from "./hitTest";
import { type ClipMarks, DIAMOND_RADIUS, diamondY } from "./keyframeMarks";
import { type ClipBadge, clipBadges, CURVE_BADGE } from "./retime";
import { trackDimmed } from "./tracks";
import {
  FADE_HANDLE_SIZE,
  type FadeEdge,
  clipFades,
  fadeHandleTop,
  fadeHandleX,
  showsFadeHandles,
} from "./fadeHandles";
import {
  drawnGainAt,
  hasVolumeLine,
  VOLUME_POINT_RADIUS,
  volumeKeys,
  volumePath,
  type VolumeSpan,
  volumeSpan,
  volumeY,
} from "./volumeLine";
import { blockRows, blockSpan, cutsOf, missingBands } from "./transitions";
import {
  BODY_TOP,
  RULER_HEIGHT,
  TRACK_HEIGHT,
  formatRulerLabel,
  rulerStep,
  timeToX,
  trackTop,
  type Viewport,
} from "./geometry";

export type TimelineTheme = {
  background: string;
  track: string;
  trackAlt: string;
  /** Lane of the main track, drawn distinctly. */
  trackMain: string;
  accent: string;
  invalid: string;
  offline: string;
  ruler: string;
  rulerText: string;
  tick: string;
  /** The playhead: gold at the top, fading to `playheadEnd` at the bottom, with a soft glow. */
  playhead: string;
  playheadEnd: string;
  playheadGlow: string;
  clipText: string;
  selected: string;
  /** The soft glow round a selected clip's outline. */
  selectedGlow: string;
  snapLine: string;
  clip: Record<TrackKind, string>;
  /** 1px outline of clips, per track kind. */
  clipBorder: Record<TrackKind, string>;
  /** Clip name and length, per track kind. */
  clipLabel: Record<TrackKind, string>;
  /** Waveform bars on clips. */
  wave: string;
  /** Strip behind the waveform under a video clip's filmstrip. */
  waveBand: string;
  /** Shade behind the clip labels at the top of a filmstrip. */
  labelShade: string;
  /** Pill behind the speed, reverse and freeze badges (text in `clipText`). */
  badge: string;
  /** Transition blocks on cuts (task 0550), and their outline. */
  transition: string;
  transitionBorder: string;
  /** Volume line on clips with sound (halo in `badge`). */
  volume: string;
  /** Compound clips (F2.90), and their outline. */
  compound: string;
  compoundBorder: string;
  /** The strip of heavy parts on the ruler. */
  cache: Record<RenderCacheState, string>;
};

/** `--clip-<kind><suffix>` for every track kind. */
function kindTokens(v: (name: string) => string, suffix: string): Record<TrackKind, string> {
  return {
    video: v(`--clip-video${suffix}`),
    audio: v(`--clip-audio${suffix}`),
    text: v(`--clip-text${suffix}`),
    caption: v(`--clip-caption${suffix}`),
    adjustment: v(`--clip-adjustment${suffix}`),
  };
}

/** Reads the colour tokens from CSS custom properties defined in `index.css`. */
export function readTheme(element: Element): TimelineTheme {
  const style = getComputedStyle(element);
  const v = (name: string) => style.getPropertyValue(name).trim();
  return {
    background: v("--timeline"),
    track: v("--track"),
    trackAlt: v("--track-alt"),
    trackMain: v("--track-main"),
    accent: v("--primary"),
    invalid: v("--destructive"),
    offline: v("--muted"),
    ruler: v("--ruler"),
    rulerText: v("--muted-foreground"),
    tick: v("--border"),
    playhead: v("--playhead"),
    playheadEnd: v("--playhead-end"),
    playheadGlow: v("--playhead-glow"),
    clipText: v("--foreground"),
    selected: v("--clip-selected"),
    selectedGlow: v("--clip-selected-glow"),
    snapLine: v("--snap-line"),
    clip: kindTokens(v, ""),
    clipBorder: kindTokens(v, "-border"),
    clipLabel: kindTokens(v, "-label"),
    wave: v("--clip-wave"),
    waveBand: v("--clip-wave-band"),
    labelShade: v("--clip-label-shade"),
    badge: v("--clip-badge"),
    transition: v("--clip-transition"),
    transitionBorder: v("--clip-transition-border"),
    volume: v("--clip-volume"),
    compound: v("--clip-compound"),
    compoundBorder: v("--clip-compound-border"),
    cache: {
      needed: v("--cache-needed"),
      rendering: v("--cache-rendering"),
      ready: v("--cache-ready"),
    },
  };
}

export type Scene = {
  width: number;
  height: number;
  tracks: TrackView[];
  viewport: Viewport;
  playhead: number;
  theme: TimelineTheme;
  mainTrack: TrackId | null;
  /** Lane height in CSS px (F2.93); `TRACK_HEIGHT` when absent. */
  trackHeight?: number;
  /** Filmstrip height as a fraction of the clip body (F2.93); 1 when absent. */
  thumbnailSize?: number;
  /** Timeline markers (F2.88), drawn as flags on the ruler. */
  markers?: readonly Marker[];
  /** In/out range (F2.97); the areas outside it are shaded. */
  range?: TimelineRange;
  /** What a speech tool is about to cut (task 0720), shaded across the lanes. */
  cutRanges?: readonly TimeRange[];
  /** The heavy parts of the timeline (task 0700), drawn as a strip on the ruler. */
  renderCache?: ShownRenderCache;
  /** Media whose file is missing; their clips get the offline look. */
  offline: ReadonlySet<MediaId>;
  offlineLabel: string;
  /** Where dragged media would land, while a drag is over the timeline. */
  drop: DropPreview | null;
  selected: ReadonlySet<ClipId>;
  /** The selected gap: its track index and span. */
  gap: { index: number; start: number; end: number } | null;
  /** The rubber band of a marquee selection, in canvas CSS px. */
  marquee: Rect | null;
  /** Time of the snap indicator while a move or trim snapped. */
  snapLine: number | null;
  /**
   * The value pill while a volume line, volume point or fade handle is dragged: canvas CSS px
   * and its text.
   */
  readout?: { x: number; y: number; text: string } | null;
  /** The selected cut (task 0550): the clip before it. */
  cut?: ClipId | null;
  /** The cut a dragged transition tile would land on: track index and time. */
  cutDrop?: { track: number; time: number } | null;
  /** Keyframe diamonds of the selected clips (F2.58), by clip id. */
  keyframes?: ReadonlyMap<ClipId, ClipMarks>;
  /** Label text for a clip's length. */
  durationText: (flicks: number) => string;
  /** The project's media by id, for clip filmstrips and waveforms. */
  media: ReadonlyMap<MediaId, MediaView_Serialize>;
  /** Decoded `media://` products; a miss queues a load and draws nothing (F1.34, F1.35). */
  products: ClipProducts;
};

export type ClipProducts = {
  tiles: TileSource<MediaView_Serialize>;
  waveforms: { get(item: MediaView_Serialize, index: number): PeakLevels | null };
};

/** Corner radius of a clip body. */
const CLIP_RADIUS = 8;
/** Opacity of the clips on a muted or hidden track (`trackDimmed`). */
const DIMMED_ALPHA = 0.4;
/** Clips narrower than this get no link or group marker. */
const LINK_MARK_MIN_WIDTH = 40;
/** Room the link marker takes; a group marker beside it needs this much more clip. */
const LINK_MARK_WIDTH = 17;
/** Height of the waveform strip under a video clip's filmstrip. */
const WAVE_STRIP_HEIGHT = 16;
/** Height of the label shade over a filmstrip. */
const LABEL_SHADE_HEIGHT = 40;
/** Badge pills after the clip length: height, inner padding and gap. */
const BADGE_HEIGHT = 15;
const BADGE_PADDING = 5;
const BADGE_GAP = 4;
/** Width of the stacked layers before a compound clip's name, and of the bands at its ends. */
const COMPOUND_SIGN_WIDTH = 13;
const COMPOUND_EDGE_WIDTH = 4;
/** Width of the wave on the speed-curve badge. */
const CURVE_SIGN_WIDTH = 14;

/** The lane height a scene draws with. */
export function sceneTrackHeight(scene: Scene): number {
  return scene.trackHeight ?? TRACK_HEIGHT;
}

/** The clip body inside a lane of `trackHeight` px. */
function bodyHeight(trackHeight: number): number {
  return trackHeight - BODY_TOP * 2;
}

/** Where the playhead line is drawn, on a whole pixel; `null` while it is out of view. */
export function playheadX(time: number, viewport: Viewport, width: number): number | null {
  const x = Math.round(timeToX(time, viewport)) + 0.5;
  return x >= 0 && x <= width ? x : null;
}

export function drawTimeline(ctx: CanvasRenderingContext2D, scene: Scene) {
  const { width, height, tracks, viewport, theme } = scene;
  const trackHeight = sceneTrackHeight(scene);
  // The panel behind the canvas paints the (translucent) timeline background.
  ctx.clearRect(0, 0, width, height);

  tracks.forEach((track, index) => {
    const top = trackTop(index, trackHeight);
    const main = track.id === scene.mainTrack;
    ctx.fillStyle = main ? theme.trackMain : index % 2 === 0 ? theme.track : theme.trackAlt;
    ctx.fillRect(0, top, width, trackHeight);
    if (main) {
      ctx.fillStyle = theme.accent;
      ctx.fillRect(0, top, 3, trackHeight);
    }
    if (scene.gap?.index === index) drawGap(ctx, scene.gap, top, scene);
    drawClips(ctx, track, top, scene);
    drawTransitions(ctx, track, index, top, scene);
  });

  if (scene.cutRanges) {
    const bottom = trackTop(tracks.length, trackHeight);
    drawCutRanges(ctx, scene.cutRanges, viewport, width, RULER_HEIGHT, bottom, theme.invalid);
  }
  if (scene.range) drawRange(ctx, scene.range, scene);
  if (scene.drop) drawDrop(ctx, scene.drop, scene);
  if (scene.snapLine !== null) drawSnapLine(ctx, scene.snapLine, scene);
  if (scene.marquee) drawMarquee(ctx, scene.marquee, theme);
  if (scene.readout) drawReadout(ctx, scene.readout, scene);
  drawRuler(ctx, scene);
  if (scene.renderCache) drawCacheStrip(ctx, scene.renderCache, viewport, width, theme.cache);
  if (scene.markers) drawMarkers(ctx, scene.markers, scene);

  const x = playheadX(scene.playhead, viewport, width);
  if (x !== null) drawPlayhead(ctx, x, height, theme);
}

/** Half the width of the playhead's triangle cap, and its height. */
const PLAYHEAD_CAP_HALF = 7;
const PLAYHEAD_CAP_HEIGHT = 12;
/** The "roots" at the playhead's foot: half their width and their height. */
const ROOTS_HALF = 60;
const ROOTS_HEIGHT = 30;

/**
 * The playhead (task 1340): a 1.5px line from gold to cyan with a soft glow, a gold downward
 * triangle on top and thin roots at the bottom, cyan to the left and gold to the right.
 */
function drawPlayhead(ctx: CanvasRenderingContext2D, x: number, height: number, theme: TimelineTheme) {
  ctx.save();
  const line = ctx.createLinearGradient(0, 0, 0, height);
  line.addColorStop(0, theme.playhead);
  line.addColorStop(1, theme.playheadEnd);
  ctx.shadowColor = theme.playheadGlow;
  ctx.shadowBlur = 8;
  ctx.strokeStyle = line;
  ctx.lineWidth = 1.5;
  ctx.beginPath();
  ctx.moveTo(x, 0);
  ctx.lineTo(x, height);
  ctx.stroke();
  ctx.fillStyle = theme.playhead;
  ctx.beginPath();
  ctx.moveTo(x - PLAYHEAD_CAP_HALF, 0);
  ctx.lineTo(x + PLAYHEAD_CAP_HALF, 0);
  ctx.lineTo(x, PLAYHEAD_CAP_HEIGHT);
  ctx.closePath();
  ctx.fill();
  ctx.shadowBlur = 0;
  ctx.globalAlpha = 0.8;
  ctx.lineWidth = 1;
  const top = height - ROOTS_HEIGHT;
  for (const [side, color] of [
    [-1, theme.playheadEnd],
    [1, theme.playhead],
  ] as const) {
    ctx.strokeStyle = color;
    ctx.beginPath();
    ctx.moveTo(x, top);
    ctx.bezierCurveTo(x, top + 18, x + side * 30, top + 12, x + side * ROOTS_HALF, height);
    ctx.moveTo(x, top + 8);
    ctx.bezierCurveTo(x + side * 3, top + 20, x + side * 18, top + 22, x + side * 32, height);
    ctx.stroke();
  }
  ctx.restore();
}

function drawRuler(ctx: CanvasRenderingContext2D, { width, viewport, theme }: Scene) {
  ctx.fillStyle = theme.ruler;
  ctx.fillRect(0, 0, width, RULER_HEIGHT);

  const step = rulerStep(viewport.flicksPerPixel);
  const minor = step / 5;
  const first = Math.floor(viewport.scroll / minor) * minor;
  const end = viewport.scroll + width * viewport.flicksPerPixel;

  ctx.strokeStyle = theme.tick;
  ctx.fillStyle = theme.rulerText;
  ctx.font = "11px 'Geist Variable', sans-serif";
  ctx.textBaseline = "top";
  ctx.beginPath();
  for (let time = first, i = Math.round(first / minor); time <= end; time += minor, i++) {
    const x = Math.round(timeToX(time, viewport)) + 0.5;
    const major = i % 5 === 0;
    ctx.moveTo(x, major ? 12 : RULER_HEIGHT - 6);
    ctx.lineTo(x, RULER_HEIGHT);
    if (major) ctx.fillText(formatRulerLabel(time, step), x + 4, 4);
  }
  ctx.stroke();
}

/** F1.36: a clip's name; a title shows its first line, so edits show up on the timeline (F2.02). */
export function clipLabel(clip: Pick<ClipView, "name" | "source">): string {
  return clip.source.kind === "text" ? firstLine(clip.source.content) || clip.name : clip.name;
}

function clipFill(clip: ClipView, kind: TrackKind, theme: TimelineTheme): string {
  // A colour label (F2.92) wins over the track colour; colour cards show their colour.
  if (clip.color) return clip.color;
  if (clip.source.kind === "compound") return theme.compound;
  return clip.source.kind === "color" ? clip.source.color : theme.clip[kind];
}

function drawClips(ctx: CanvasRenderingContext2D, track: TrackView, top: number, scene: Scene) {
  const { width, viewport, theme } = scene;
  const height = sceneTrackHeight(scene);
  const body = bodyHeight(height);
  const alpha = trackDimmed(track) ? DIMMED_ALPHA : 1;
  // A pixel of slack on both sides: the exact test is the one below.
  const { first, end } = clipRange(
    track.clips,
    viewport.scroll - viewport.flicksPerPixel,
    viewport.scroll + (width + 1) * viewport.flicksPerPixel,
  );
  for (let i = first; i < end; i++) {
    const clip = track.clips[i];
    if (!clip) continue;
    const x = timeToX(clip.start, viewport);
    const w = clip.duration / viewport.flicksPerPixel;
    if (x > width || x + w < 0) continue;
    const { source } = clip;
    const fromMedia = source.kind === "media" || source.kind === "freeze";
    const offline = fromMedia && scene.offline.has(source.media);
    ctx.globalAlpha = alpha;
    ctx.fillStyle = offline ? theme.offline : clipFill(clip, track.kind, theme);
    ctx.beginPath();
    ctx.roundRect(x + 0.5, top + BODY_TOP, Math.max(2, w - 1), body, CLIP_RADIUS);
    ctx.fill();
    ctx.save();
    ctx.clip();
    if (offline) drawHatch(ctx, x, top, w, theme.invalid, height);
    else if (fromMedia) drawClipMedia(ctx, clip, source.media, track.kind, x, w, top, scene);
    else if (source.kind === "compound") drawCompoundEdges(ctx, x, w, top + BODY_TOP, body, theme);
    // F1.36: the name, and the length under it (with the offline note for a missing file).
    const label = theme.clipLabel[track.kind];
    ctx.fillStyle = label;
    ctx.font = "500 12px 'Geist Variable', sans-serif";
    ctx.textBaseline = "top";
    const left = Math.max(x, 0) + 8;
    const sign = source.kind === "compound" ? COMPOUND_SIGN_WIDTH + 5 : 0;
    if (sign > 0) drawCompoundSign(ctx, left, top + 15, label);
    ctx.fillText(clipLabel(clip), left + sign, top + 9);
    const duration = scene.durationText(clip.duration);
    ctx.font = "500 11px 'Geist Variable', sans-serif";
    ctx.globalAlpha = 0.75 * alpha;
    ctx.fillText(duration, left, top + 27);
    ctx.globalAlpha = alpha;
    let after = left + ctx.measureText(duration).width + 8;
    if (offline) {
      ctx.fillStyle = theme.invalid;
      ctx.font = "600 11px 'Geist Variable', sans-serif";
      ctx.fillText(scene.offlineLabel, after, top + 27);
      after += ctx.measureText(scene.offlineLabel).width + 8;
    }
    drawBadges(ctx, clipBadges(clip), after, top + 25, Math.min(x + w, width) - 6, theme);
    const markRight = Math.min(x + w, width) - 10;
    if (clip.link && w >= LINK_MARK_MIN_WIDTH) drawLinkMark(ctx, markRight, top + 13, theme.clipText);
    const groupMark = groupMarkOffset(clip, w);
    if (groupMark !== null) drawGroupMark(ctx, markRight - groupMark, top + 13, theme);
    drawClipMarkers(ctx, clip, x, w, top, height, theme);
    if (hasVolumeLine(clip)) drawVolumeLine(ctx, clip, x, w, top, scene, alpha, track.locked);
    ctx.restore();
    // The clip's own 1px outline, inside its edge.
    ctx.strokeStyle = source.kind === "compound" ? theme.compoundBorder : theme.clipBorder[track.kind];
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.roundRect(x + 1, top + BODY_TOP + 0.5, Math.max(1, w - 2), body - 1, CLIP_RADIUS);
    ctx.stroke();
    ctx.globalAlpha = 1;
    if (scene.selected.has(clip.id)) {
      // A single gold frame with a soft glow.
      ctx.save();
      ctx.strokeStyle = theme.selected;
      ctx.shadowColor = theme.selectedGlow;
      ctx.shadowBlur = 14;
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      ctx.roundRect(x + 1.25, top + BODY_TOP + 0.75, Math.max(2, w - 2.5), body - 1.5, CLIP_RADIUS);
      ctx.stroke();
      ctx.restore();
    }
    const marks = scene.keyframes?.get(clip.id);
    if (marks) drawDiamonds(ctx, clip.start, marks, diamondY(top, height), scene);
  }
}

/**
 * The transitions of a video track (task 0550): a block over each window in the lower half of the
 * clips, with the parts that no source media covers hatched (held frame, §4.5), a missing package
 * in the error colour, and the selected cut outlined (a bare cut as a short bar). The cut a
 * dragged transition tile would land on is highlighted.
 */
function drawTransitions(
  ctx: CanvasRenderingContext2D,
  track: TrackView,
  index: number,
  top: number,
  scene: Scene,
) {
  const { width, viewport, theme } = scene;
  const height = sceneTrackHeight(scene);
  const rows = blockRows(top, height);
  const rowHeight = rows.y1 - rows.y0;
  const alpha = trackDimmed(track) ? DIMMED_ALPHA : 1;
  for (const cut of cutsOf(track, index)) {
    const transition = cut.left.transition;
    const selected = scene.cut === cut.left.id;
    const dropping = scene.cutDrop?.track === index && scene.cutDrop.time === cut.time;
    const cx = timeToX(cut.time, viewport);
    if (!transition) {
      if (!selected && !dropping) continue;
      if (cx < -8 || cx > width + 8) continue;
      ctx.save();
      ctx.fillStyle = dropping ? theme.accent : theme.selected;
      ctx.fillRect(Math.round(cx) - 2, top + BODY_TOP, 4, bodyHeight(height));
      ctx.restore();
      continue;
    }
    const { x0, x1 } = blockSpan(cut.time, transition.duration, viewport);
    if (x1 < 0 || x0 > width) continue;
    const color = transition.missing ? theme.invalid : theme.transition;
    ctx.save();
    ctx.globalAlpha = 0.85 * alpha;
    ctx.fillStyle = color;
    ctx.beginPath();
    ctx.roundRect(x0, rows.y0, x1 - x0, rowHeight, 4);
    ctx.fill();
    if (!transition.missing) {
      ctx.strokeStyle = theme.transitionBorder;
      ctx.lineWidth = 1;
      ctx.stroke();
    }
    ctx.clip();
    ctx.globalAlpha = alpha;
    for (const band of missingBands(cut.time, transition.duration, cut.left.handles, cut.right.handles)) {
      const bx = timeToX(band.start, viewport);
      const bw = (band.end - band.start) / viewport.flicksPerPixel;
      ctx.save();
      ctx.beginPath();
      ctx.rect(bx, rows.y0, bw, rowHeight);
      ctx.clip();
      drawHatch(ctx, bx, rows.y0, bw, theme.background, rowHeight);
      ctx.restore();
    }
    if (transition.missing) drawHatch(ctx, x0, rows.y0, x1 - x0, theme.background, rowHeight);
    // Two triangles meeting at the cut: the cross-over.
    ctx.globalAlpha = 0.9 * alpha;
    ctx.fillStyle = theme.background;
    const mid = (rows.y0 + rows.y1) / 2;
    const r = Math.min(5, (x1 - x0) / 4, rowHeight / 3);
    ctx.beginPath();
    ctx.moveTo(cx - r, mid - r);
    ctx.lineTo(cx, mid);
    ctx.lineTo(cx - r, mid + r);
    ctx.moveTo(cx + r, mid - r);
    ctx.lineTo(cx, mid);
    ctx.lineTo(cx + r, mid + r);
    ctx.fill();
    ctx.restore();
    if (selected || dropping) {
      ctx.save();
      ctx.strokeStyle = dropping ? theme.accent : theme.selected;
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.roundRect(x0 + 1, rows.y0 + 1, x1 - x0 - 2, rowHeight - 2, 3);
      ctx.stroke();
      ctx.restore();
    }
  }
}

/** Opacity of fade handles on a locked track (shown, not draggable). */
const LOCKED_HANDLE_ALPHA = 0.4;
/** Opacity of the shade over the part of a clip a fade attenuates. */
const FADE_SHADE_ALPHA = 0.35;
/** Straight pieces a curved fade ramp is drawn with. */
const FADE_RAMP_STEPS = 16;

/**
 * The volume line of a clip with sound (`volumeLine.ts`): its static volume as a straight line,
 * or its keyframed curve with a point per keyframe, in the volume colour over a dark halo so it
 * reads over the waveform. Then the fades (`fadeHandles.ts`): a ramp from the body's bottom
 * corner to the line at the knee, the area above it shaded, and a square handle at the top.
 */
function drawVolumeLine(
  ctx: CanvasRenderingContext2D,
  clip: ClipView,
  x: number,
  w: number,
  top: number,
  scene: Scene,
  alpha: number,
  locked: boolean,
) {
  const { viewport, theme } = scene;
  const trackHeight = sceneTrackHeight(scene);
  const span = volumeSpan(top, trackHeight);
  const fades = clipFades(clip);
  if (fades.fadeIn > 0) drawFadeRamp(ctx, clip, "in", top, span, scene, alpha);
  if (fades.fadeOut > 0) drawFadeRamp(ctx, clip, "out", top, span, scene, alpha);

  const path = volumePath(clip, x, span, viewport.flicksPerPixel);
  ctx.globalAlpha = alpha;
  ctx.beginPath();
  ctx.moveTo(path.x, path.y);
  for (const op of path.ops) {
    if (op.kind === "line") ctx.lineTo(op.x, op.y);
    else ctx.bezierCurveTo(op.c1x, op.c1y, op.c2x, op.c2y, op.x, op.y);
  }
  ctx.strokeStyle = theme.badge;
  ctx.lineWidth = 3;
  ctx.stroke();
  ctx.strokeStyle = theme.volume;
  ctx.lineWidth = 1;
  ctx.stroke();

  const keys = volumeKeys(clip);
  if (keys.length > 0) {
    ctx.fillStyle = theme.volume;
    ctx.strokeStyle = theme.badge;
    ctx.lineWidth = 1.5;
    for (const key of keys) {
      const px = x + key.time / viewport.flicksPerPixel;
      if (px < -VOLUME_POINT_RADIUS || px > scene.width + VOLUME_POINT_RADIUS) continue;
      ctx.beginPath();
      ctx.arc(px, volumeY(key.gain, span), VOLUME_POINT_RADIUS, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();
    }
  }

  if (showsFadeHandles(trackHeight) && w >= FADE_HANDLE_SIZE) {
    ctx.globalAlpha = alpha * (locked ? LOCKED_HANDLE_ALPHA : 1);
    const handleTop = fadeHandleTop(top);
    for (const edge of ["in", "out"] as const) {
      const cx = fadeHandleX(clip, edge, viewport).handle;
      ctx.fillStyle = theme.volume;
      ctx.strokeStyle = theme.badge;
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.rect(
        Math.round(cx - FADE_HANDLE_SIZE / 2) + 0.5,
        handleTop + 0.5,
        FADE_HANDLE_SIZE,
        FADE_HANDLE_SIZE,
      );
      ctx.fill();
      ctx.stroke();
    }
  }
  ctx.globalAlpha = alpha;
}

/**
 * One fade of a clip: the area above the ramp shaded (the part the fade makes quieter) and the
 * ramp from the body's bottom corner up to the volume line at the knee.
 */
function drawFadeRamp(
  ctx: CanvasRenderingContext2D,
  clip: ClipView,
  edge: FadeEdge,
  top: number,
  span: VolumeSpan,
  scene: Scene,
  alpha: number,
) {
  const { viewport, theme } = scene;
  const { knee } = fadeHandleX(clip, edge, viewport);
  const left = timeToX(clip.start, viewport);
  const corner = edge === "in" ? left : left + clip.duration / viewport.flicksPerPixel;
  const kneeTime = Math.round((knee - left) * viewport.flicksPerPixel);
  const kneeY = volumeY(drawnGainAt(clip, kneeTime), span);
  const bodyTop = top + BODY_TOP;
  const bottom = span.bottom;
  const curve = (edge === "in" ? clip.audio?.fadeInCurve : clip.audio?.fadeOutCurve) ?? "linear";
  // From silence at the corner to the knee, in the shape of the fade (F3.22).
  const steps = curve === "linear" ? 1 : FADE_RAMP_STEPS;
  const traceRamp = () => {
    ctx.moveTo(corner, bottom);
    for (let i = 1; i <= steps; i++) {
      const x = i / steps;
      ctx.lineTo(corner + (knee - corner) * x, bottom + (kneeY - bottom) * fadeGain(curve, x));
    }
  };
  ctx.globalAlpha = alpha * FADE_SHADE_ALPHA;
  ctx.fillStyle = theme.background;
  ctx.beginPath();
  traceRamp();
  ctx.lineTo(knee, bodyTop);
  ctx.lineTo(corner, bodyTop);
  ctx.closePath();
  ctx.fill();
  ctx.globalAlpha = alpha;
  ctx.beginPath();
  traceRamp();
  ctx.strokeStyle = theme.badge;
  ctx.lineWidth = 3;
  ctx.stroke();
  ctx.strokeStyle = theme.volume;
  ctx.lineWidth = 1;
  ctx.stroke();
}

/** The value pill next to the pointer while a volume line, point or fade handle is dragged. */
function drawReadout(
  ctx: CanvasRenderingContext2D,
  readout: { x: number; y: number; text: string },
  { width, theme }: Scene,
) {
  ctx.font = "600 11px 'Geist Variable', sans-serif";
  ctx.textBaseline = "middle";
  const textWidth = ctx.measureText(readout.text).width;
  const pillWidth = textWidth + BADGE_PADDING * 2;
  // Right of the pointer, flipped to its left near the canvas edge; above the line.
  const x = readout.x + 12 + pillWidth > width ? readout.x - 12 - pillWidth : readout.x + 12;
  const y = Math.max(RULER_HEIGHT + 2, readout.y - BADGE_HEIGHT - 6);
  ctx.fillStyle = theme.badge;
  ctx.beginPath();
  ctx.roundRect(x, y, pillWidth, BADGE_HEIGHT + 2, 4);
  ctx.fill();
  ctx.fillStyle = theme.volume;
  ctx.fillText(readout.text, x + BADGE_PADDING, y + (BADGE_HEIGHT + 2) / 2);
}

/** Keyframe diamonds (F2.58): filled in the text colour, selected ones in the selection colour. */
function drawDiamonds(
  ctx: CanvasRenderingContext2D,
  start: number,
  marks: ClipMarks,
  y: number,
  { width, viewport, theme }: Scene,
) {
  const r = DIAMOND_RADIUS;
  ctx.save();
  ctx.lineWidth = 1.5;
  ctx.strokeStyle = theme.background;
  for (const time of marks.times) {
    const x = Math.round(timeToX(start + time, viewport)) + 0.5;
    if (x < -r || x > width + r) continue;
    ctx.fillStyle = marks.selected.has(time) ? theme.selected : theme.clipText;
    ctx.beginPath();
    ctx.moveTo(x, y - r);
    ctx.lineTo(x + r, y);
    ctx.lineTo(x, y + r);
    ctx.lineTo(x - r, y);
    ctx.closePath();
    ctx.fill();
    ctx.stroke();
  }
  ctx.restore();
}

/** Least distance of two marker ticks of one colour, px. */
const MARKER_TICK_GAP = 6;

/** Small ticks along a clip's bottom edge: its markers (F2.89), with a dark halo like the volume line. */
function drawClipMarkers(
  ctx: CanvasRenderingContext2D,
  clip: ClipView,
  x: number,
  w: number,
  top: number,
  height: number,
  theme: TimelineTheme,
) {
  if (clip.markers.length === 0) return;
  const bottom = top + height - BODY_TOP;
  // The beats of a whole song would melt into one band when zoomed out: ticks that would touch the
  // one before in the same colour are left out.
  let last = { x: Number.NEGATIVE_INFINITY, color: "" };
  for (const marker of clip.markers) {
    const mx = x + marker.time / (clip.duration / w || 1);
    if (mx < x || mx > x + w) continue;
    if (mx - last.x < MARKER_TICK_GAP && marker.color === last.color) continue;
    last = { x: mx, color: marker.color };
    ctx.fillStyle = theme.badge;
    ctx.fillRect(Math.round(mx) - 2, bottom - 9, 5, 9);
    ctx.fillStyle = marker.color;
    ctx.fillRect(Math.round(mx) - 1, bottom - 8, 3, 8);
  }
  ctx.fillStyle = theme.clipText;
}

/**
 * The filmstrip (video and freeze-frame clips) and waveform (audio clips, and video clips that
 * still play their own sound) of a media clip, over its used source range (`clipSourceMap`: the
 * speed or speed curve stretches it, reverse mirrors it, a freeze frame repeats one frame). The clip's rounded
 * rectangle is the clip path already. Products not loaded yet are skipped and drawn when they
 * arrive.
 */
function drawClipMedia(
  ctx: CanvasRenderingContext2D,
  clip: ClipView,
  media: MediaId,
  kind: TrackKind,
  x: number,
  w: number,
  top: number,
  scene: Scene,
) {
  const item = scene.media.get(media);
  const map = clipSourceMap(clip);
  if (!item || !map) return;
  const { viewport, width, theme, products } = scene;
  const height = sceneTrackHeight(scene);
  const body = bodyHeight(height);
  const filmstrip = kind === "video" && item.kind === "video" ? item.filmstrip : null;
  const sound = item.audio !== null && (kind === "audio" || (kind === "video" && clip.audio != null));
  const bodyTop = top + BODY_TOP;
  const left = Math.max(x, 0);
  const visible = Math.min(x + w, width) - left;
  const strip = filmstrip !== null;
  // F2.93: thumbnail size scales the filmstrip, so the track colour shows below smaller thumbnails.
  const stripHeight = Math.round((sound ? body - WAVE_STRIP_HEIGHT : body) * (scene.thumbnailSize ?? 1));
  if (filmstrip) {
    drawFilmstrip(ctx, filmstrip, products.tiles, item, map, x, w, bodyTop, stripHeight, viewport, width);
  }
  const peaks = sound ? products.waveforms.get(item, 0) : null;
  if (sound) {
    const waveTop = strip ? bodyTop + body - WAVE_STRIP_HEIGHT : bodyTop;
    const waveHeight = strip ? WAVE_STRIP_HEIGHT : body;
    if (strip) {
      ctx.fillStyle = theme.waveBand;
      ctx.fillRect(left, waveTop, visible, waveHeight);
    }
    if (peaks) {
      ctx.fillStyle = theme.wave;
      drawClipWaveform(ctx, peaks, map, x, w, waveTop + 1, waveHeight - 2, viewport, width);
    }
  }
  // Keeps the name and length readable over the pictures.
  if (strip || peaks) {
    const shadeHeight = Math.min(LABEL_SHADE_HEIGHT, body);
    ctx.save();
    ctx.translate(0, bodyTop);
    ctx.fillStyle = labelShade(ctx, theme.labelShade, shadeHeight);
    ctx.fillRect(left, 0, visible, shadeHeight);
    ctx.restore();
  }
}

/**
 * The speed, speed-curve, reverse and freeze badges as pills from `x` on the length line, while they fit
 * before `right` (a narrow clip shows fewer or none).
 */
function drawBadges(
  ctx: CanvasRenderingContext2D,
  badges: readonly ClipBadge[],
  x: number,
  y: number,
  right: number,
  theme: TimelineTheme,
) {
  if (badges.length === 0) return;
  ctx.font = "600 10px 'Geist Variable', sans-serif";
  ctx.textBaseline = "middle";
  let left = x;
  for (const badge of badges) {
    const text = badge === CURVE_BADGE ? null : badge;
    const w = (text === null ? CURVE_SIGN_WIDTH : ctx.measureText(text).width) + 2 * BADGE_PADDING;
    if (left + w > right) break;
    ctx.fillStyle = theme.badge;
    ctx.beginPath();
    ctx.roundRect(left, y, w, BADGE_HEIGHT, 4);
    ctx.fill();
    ctx.fillStyle = theme.clipText;
    if (text === null) drawCurveSign(ctx, left + BADGE_PADDING, y + BADGE_HEIGHT / 2, theme.clipText);
    else ctx.fillText(text, left + BADGE_PADDING, y + BADGE_HEIGHT / 2 + 0.5);
    left += w + BADGE_GAP;
  }
  ctx.textBaseline = "top";
}

/** One wave, slow to fast and back: the clip has a speed curve (F2.95). */
function drawCurveSign(ctx: CanvasRenderingContext2D, x: number, mid: number, color: string) {
  const half = CURVE_SIGN_WIDTH / 2;
  ctx.strokeStyle = color;
  ctx.lineWidth = 1.5;
  ctx.beginPath();
  ctx.moveTo(x, mid + 3);
  ctx.bezierCurveTo(x + half / 2, mid + 3, x + half / 2, mid - 3, x + half, mid - 3);
  ctx.bezierCurveTo(x + half * 1.5, mid - 3, x + half * 1.5, mid + 3, x + 2 * half, mid + 3);
  ctx.stroke();
}

/** The label shade gradient, in coordinates relative to the clip body's top; built once per colour. */
const labelShades = new WeakMap<
  CanvasRenderingContext2D,
  { color: string; height: number; gradient: CanvasGradient }
>();

function labelShade(ctx: CanvasRenderingContext2D, color: string, height: number): CanvasGradient {
  const cached = labelShades.get(ctx);
  if (cached?.color === color && cached.height === height) return cached.gradient;
  const gradient = ctx.createLinearGradient(0, 0, 0, height);
  gradient.addColorStop(0, color);
  gradient.addColorStop(1, "transparent");
  labelShades.set(ctx, { color, height, gradient });
  return gradient;
}

/** Two interlocking rings at the clip's top-right corner: the clip is linked (§3.5). */
function drawLinkMark(ctx: CanvasRenderingContext2D, right: number, y: number, color: string) {
  ctx.save();
  ctx.strokeStyle = color;
  ctx.globalAlpha *= 0.85;
  ctx.lineWidth = 1.5;
  for (const cx of [right - 7, right - 2]) {
    ctx.beginPath();
    ctx.roundRect(cx - 4, y - 2.5, 8, 5, 2.5);
    ctx.stroke();
  }
  ctx.restore();
}

/**
 * How far left of the marker corner a clip `w` px wide draws its group marker: beside the link
 * marker when it has one. `null` for a clip in no group, or too narrow for its markers.
 */
export function groupMarkOffset(clip: Pick<ClipView, "link" | "group">, w: number): number | null {
  if (!clip.group) return null;
  const offset = clip.link ? LINK_MARK_WIDTH : 0;
  return w >= LINK_MARK_MIN_WIDTH + offset ? offset : null;
}

/** Three stacked layers: the clip holds other clips (F2.90). */
function drawCompoundSign(ctx: CanvasRenderingContext2D, x: number, mid: number, color: string) {
  const half = COMPOUND_SIGN_WIDTH / 2;
  ctx.save();
  ctx.strokeStyle = color;
  ctx.lineWidth = 1.3;
  ctx.lineJoin = "round";
  ctx.beginPath();
  ctx.moveTo(x + half, mid - 6);
  ctx.lineTo(x + 2 * half, mid - 2.5);
  ctx.lineTo(x + half, mid + 1);
  ctx.lineTo(x, mid - 2.5);
  ctx.closePath();
  for (const y of [mid + 0.5, mid + 3.5]) {
    ctx.moveTo(x, y);
    ctx.lineTo(x + half, y + 3.5);
    ctx.lineTo(x + 2 * half, y);
  }
  ctx.stroke();
  ctx.restore();
}

/** Darker bands at both ends of a compound clip, like the sides of a box (clipped to the body). */
function drawCompoundEdges(
  ctx: CanvasRenderingContext2D,
  x: number,
  w: number,
  y: number,
  height: number,
  theme: TimelineTheme,
) {
  if (w < COMPOUND_EDGE_WIDTH * 4) return;
  ctx.fillStyle = theme.badge;
  ctx.fillRect(x, y, COMPOUND_EDGE_WIDTH, height);
  ctx.fillRect(x + w - COMPOUND_EDGE_WIDTH, y, COMPOUND_EDGE_WIDTH, height);
}

/**
 * Two overlapping squares at the top right of a grouped clip (design §2.5), on a badge pill so
 * that they stay readable over the name of a short clip and over a filmstrip.
 */
function drawGroupMark(ctx: CanvasRenderingContext2D, right: number, y: number, theme: TimelineTheme) {
  ctx.save();
  ctx.fillStyle = theme.badge;
  ctx.beginPath();
  ctx.roundRect(right - 12.5, y - 8.5, 18, 18, 4);
  ctx.fill();
  ctx.strokeStyle = theme.clipText;
  ctx.lineWidth = 1.5;
  for (const [dx, dy] of [
    [-9, -5],
    [-5, -1],
  ] as const) {
    ctx.beginPath();
    ctx.roundRect(right + dx, y + dy, 7, 7, 1.5);
    ctx.stroke();
  }
  ctx.restore();
}

/** The selected gap: a translucent fill with an outline in the selection colour. */
function drawGap(
  ctx: CanvasRenderingContext2D,
  gap: { start: number; end: number },
  top: number,
  scene: Scene,
) {
  const { viewport, theme } = scene;
  const x = timeToX(gap.start, viewport);
  const w = (gap.end - gap.start) / viewport.flicksPerPixel;
  const height = sceneTrackHeight(scene);
  ctx.save();
  ctx.fillStyle = theme.selected;
  ctx.strokeStyle = theme.selected;
  ctx.globalAlpha = 0.18;
  ctx.fillRect(x, top + BODY_TOP, w, bodyHeight(height));
  ctx.globalAlpha = 1;
  ctx.lineWidth = 1;
  ctx.setLineDash([4, 3]);
  ctx.strokeRect(
    Math.round(x) + 0.5,
    top + BODY_TOP + 0.5,
    Math.max(1, Math.round(w) - 1),
    bodyHeight(height) - 1,
  );
  ctx.restore();
}

/** Diagonal stripes: the offline placeholder look (clip path already set). */
function drawHatch(
  ctx: CanvasRenderingContext2D,
  x: number,
  top: number,
  w: number,
  color: string,
  height: number,
) {
  ctx.strokeStyle = color;
  ctx.globalAlpha = 0.35;
  ctx.lineWidth = 2;
  ctx.beginPath();
  for (let sx = Math.floor(x / 12) * 12 - height; sx < x + w; sx += 12) {
    ctx.moveTo(sx, top + height);
    ctx.lineTo(sx + height, top);
  }
  ctx.stroke();
  ctx.globalAlpha = 1;
}

/** The ghost of a drop: a clip outline on the track, or an insertion line for a new track. */
function drawDrop(ctx: CanvasRenderingContext2D, drop: DropPreview, scene: Scene) {
  const { width, viewport, theme } = scene;
  const trackHeight = sceneTrackHeight(scene);
  const color = drop.valid ? theme.accent : theme.invalid;
  const x = timeToX(drop.start, viewport);
  const w = Math.max(4, drop.duration / viewport.flicksPerPixel);
  ctx.save();
  ctx.strokeStyle = color;
  ctx.fillStyle = color;
  if (drop.kind === "track") {
    const top = trackTop(drop.index, trackHeight);
    ctx.globalAlpha = 0.3;
    ctx.beginPath();
    ctx.roundRect(x + 0.5, top + 3, w - 1, trackHeight - 6, 6);
    ctx.fill();
    ctx.globalAlpha = 1;
    ctx.lineWidth = 2;
    ctx.stroke();
    if (drop.insert) {
      ctx.fillRect(Math.round(x) - 1, top, 3, trackHeight);
    }
  } else {
    const y = trackTop(drop.index, trackHeight) - 1;
    ctx.fillRect(0, y - 1, width, 2);
    ctx.globalAlpha = 0.3;
    ctx.beginPath();
    ctx.roundRect(x + 0.5, y + 2, w - 1, trackHeight / 2, 6);
    ctx.fill();
    ctx.globalAlpha = 1;
  }
  ctx.restore();
  if (drop.snap !== null) drawSnapLine(ctx, drop.snap, scene);
}

/** The dashed line where a drop, move or trim snapped. */
function drawSnapLine(ctx: CanvasRenderingContext2D, time: number, { height, viewport, theme }: Scene) {
  const x = Math.round(timeToX(time, viewport)) + 0.5;
  ctx.save();
  ctx.strokeStyle = theme.snapLine;
  ctx.lineWidth = 1;
  ctx.setLineDash([4, 3]);
  ctx.beginPath();
  ctx.moveTo(x, RULER_HEIGHT);
  ctx.lineTo(x, height);
  ctx.stroke();
  ctx.restore();
}

function drawMarquee(ctx: CanvasRenderingContext2D, rect: Rect, theme: TimelineTheme) {
  const r = normalizeRect(rect);
  ctx.save();
  ctx.fillStyle = theme.selected;
  ctx.strokeStyle = theme.selected;
  ctx.globalAlpha = 0.12;
  ctx.fillRect(r.x0, r.y0, r.x1 - r.x0, r.y1 - r.y0);
  ctx.globalAlpha = 0.8;
  ctx.lineWidth = 1;
  ctx.strokeRect(Math.round(r.x0) + 0.5, Math.round(r.y0) + 0.5, r.x1 - r.x0, r.y1 - r.y0);
  ctx.restore();
}

/**
 * The in/out range (F2.97): everything outside it is shaded and the two ends get handles in the
 * ruler. A range with one end set shades the side before the in point or after the out point.
 */
function drawRange(ctx: CanvasRenderingContext2D, range: TimelineRange, scene: Scene) {
  const { width, height, viewport, theme } = scene;
  const inX = range.in === null ? null : timeToX(range.in, viewport);
  const outX = range.out === null ? null : timeToX(range.out, viewport);
  ctx.save();
  ctx.fillStyle = theme.background;
  ctx.globalAlpha = 0.55;
  if (inX !== null && inX > 0) ctx.fillRect(0, RULER_HEIGHT, Math.min(inX, width), height - RULER_HEIGHT);
  if (outX !== null && outX < width) {
    ctx.fillRect(Math.max(0, outX), RULER_HEIGHT, width - Math.max(0, outX), height - RULER_HEIGHT);
  }
  ctx.globalAlpha = 1;
  ctx.strokeStyle = theme.selected;
  ctx.fillStyle = theme.selected;
  ctx.lineWidth = 1;
  for (const x of [inX, outX]) {
    if (x === null || x < 0 || x > width) continue;
    const px = Math.round(x) + 0.5;
    ctx.beginPath();
    ctx.moveTo(px, RULER_HEIGHT - 4);
    ctx.lineTo(px, height);
    ctx.stroke();
    ctx.beginPath();
    ctx.moveTo(px - 5, RULER_HEIGHT - 4);
    ctx.lineTo(px + 5, RULER_HEIGHT - 4);
    ctx.lineTo(px, RULER_HEIGHT + 3);
    ctx.closePath();
    ctx.fill();
  }
  ctx.restore();
}

/** Timeline markers (F2.88): a flag at the bottom of the ruler and a faint line down the lanes. */
function drawMarkers(ctx: CanvasRenderingContext2D, markers: readonly Marker[], scene: Scene) {
  const { width, height, viewport } = scene;
  ctx.save();
  for (const marker of markers) {
    const x = Math.round(timeToX(marker.time, viewport)) + 0.5;
    if (x < 0 || x > width) continue;
    ctx.strokeStyle = marker.color;
    ctx.fillStyle = marker.color;
    ctx.globalAlpha = 0.35;
    ctx.beginPath();
    ctx.moveTo(x, RULER_HEIGHT);
    ctx.lineTo(x, height);
    ctx.stroke();
    ctx.globalAlpha = 1;
    ctx.beginPath();
    ctx.moveTo(x, RULER_HEIGHT - 8);
    ctx.lineTo(x + 8, RULER_HEIGHT - 8);
    ctx.lineTo(x + 8, RULER_HEIGHT - 2);
    ctx.lineTo(x, RULER_HEIGHT - 2);
    ctx.closePath();
    ctx.fill();
  }
  ctx.restore();
}
