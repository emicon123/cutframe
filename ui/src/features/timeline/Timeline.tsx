import {
  ArrowRight,
  AudioLines,
  Blend,
  Circle,
  Film,
  Flag,
  FoldHorizontal,
  LetterText,
  Link2,
  Magnet,
  Maximize2,
  Mic,
  Minus,
  Plus,
  ScanEye,
  Scissors,
  SlidersHorizontal,
  SlidersVertical,
  Square,
  Trash2,
  Type,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import { type ComponentType, useEffect, useRef, useState } from "react";
import { useStore } from "zustand";

import {
  type ClipId,
  commands,
  type Marker,
  type MediaId,
  type MediaView_Serialize,
  type TrackKind,
  type TrackView,
} from "@/bindings";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Slider } from "@/components/ui/slider";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import {
  type ActionId,
  actionLabel,
  actionTooltip,
  getAction,
  isEnabled,
  SHAPE_ACTION_IDS,
  useActionContext,
} from "@/features/editor/actions";
import { LoudnessButton } from "@/features/audio/LoudnessButton";
import { MixerPanel } from "@/features/audio/MixerPanel";
import { MasterStrip } from "@/features/audio/MasterStrip";
import { t } from "@/i18n";
import { beginGesture } from "@/ipc/gesture";
import { modKeyLabel } from "@/features/editor/actions";
import { importPathsForPlacement } from "@/features/media-bin/importActions";
import { effectDragStore, registerEffectDropZone, type EffectDrag } from "@/features/library/effectDragStore";
import { applyTransition } from "@/features/transitions/transitionActions";
import { applyEffect } from "@/features/effects/effectActions";
import { STACK_KIND } from "@/features/effects/effectStack";
import { addAdjustmentLayer, applyLookPackage } from "@/features/looks/lookActions";
import { isLookKind, lookDrop } from "@/features/looks/looks";
import { SHAPE_KINDS } from "@/features/shapes/shapeStyle";
import { editTextClip } from "@/features/text/addText";
import { useFileDrop } from "@/features/media-bin/useFileDrop";
import { isZoomWheel } from "@/lib/platform";
import { formatClipDuration, frameDuration } from "@/lib/time";
import { cn } from "@/lib/utils";
import { run } from "@/stores/appStore";
import { cutPreviewStore } from "@/stores/cutPreviewStore";
import { mediaDragStore, registerDropZone } from "@/stores/mediaDragStore";
import { displayTime, playheadStore } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { keyframeSelectionStore } from "@/stores/keyframeSelectionStore";
import { renderCacheStore, shownRenderCache } from "@/stores/renderCacheStore";
import { selectionStore } from "@/stores/selectionStore";
import { useThemeStore } from "@/stores/themeStore";
import {
  holdManualScroll,
  scrollManually,
  setLaneWidth,
  setViewport,
  timelineViewStore,
} from "@/stores/timelineViewStore";
import {
  MAX_THUMBNAIL_SIZE,
  MAX_TRACK_HEIGHT,
  MIN_THUMBNAIL_SIZE,
  MIN_TRACK_HEIGHT,
  useUiStore,
} from "@/stores/uiStore";

import {
  DEFAULT_VIEWPORT,
  RULER_HEIGHT,
  TIMELINE_CANVAS_TEST_ID,
  TIMELINE_SCROLLBAR_TEST_ID,
  TRACK_GAP,
  ZOOM_SLIDER_STEPS,
  scrollBy,
  scrollExtent,
  sliderToZoom,
  trackTop,
  xToTime,
  zoomAt,
  zoomToSlider,
  type Viewport,
} from "./geometry";
import { addMediaClips } from "./addActions";
import { createAutoScroll, USER_HOLD_MS } from "./autoScroll";
import { cacheStateAt } from "./cacheStrip";
import { ClipContextMenu } from "./ClipContextMenu";
import { CompoundBreadcrumb } from "./CompoundBreadcrumb";
import { openCompoundClip } from "./compounds";
import { ReplaceMediaDialog } from "./ReplaceMediaDialog";
import { closeReplaceMedia, replaceMediaStore } from "./replaceMediaStore";
import { type Hit, hitTest } from "./hitTest";
import { MarkersPanel } from "./MarkersPanel";
import { createHeaderSelector } from "./headerTracks";
import { TrackHeaders } from "./TrackHeaders";
import { locateGap } from "./gap";
import { dropPayload, dropPlacement, dropPreview, type DropPreview } from "./drop";
import { keyframeHit, keyframeMarks } from "./keyframeMarks";
import { createClipMedia } from "./clipMedia";
import { setZoomLevel } from "./navActions";
import { attachPointerInteraction, type PointerOverlay } from "./pointer";
import { createPlayheadLayer, playheadX } from "./playheadLayer";
import { drawTimeline, readTheme, type TimelineTheme } from "./renderer";
import { createTimelineSkimmer } from "./skimming";
import { toFrameGrid } from "./snapping";
import { cutDropTarget, transitionHit } from "./transitions";
import { volumeLineHit, volumePointHit } from "./volumeLine";

const EMPTY_TRACKS: TrackView[] = [];
const EMPTY_MEDIA: MediaView_Serialize[] = [];
const EMPTY_MARKERS: Marker[] = [];

/** The media lookups the canvas draws with, rebuilt only for a new media list. */
function createMediaLookup() {
  let list: readonly MediaView_Serialize[] | null = null;
  let lookup: { media: ReadonlyMap<MediaId, MediaView_Serialize>; offline: ReadonlySet<MediaId> };
  return (next: readonly MediaView_Serialize[]) => {
    if (next !== list) {
      list = next;
      lookup = {
        media: new Map(next.map((item) => [item.id, item])),
        offline: new Set(next.filter((item) => item.status === "offline").map((item) => item.id)),
      };
    }
    return lookup;
  };
}

/** A double-click on a volume line: back to 100 % as one undo step (nothing when it is already). */
function resetVolume(clip: ClipId, gain: number) {
  if (gain === 1) return;
  void beginGesture<number>((value, phase) =>
    commands.setClipProperty([clip], { property: "volume", value }, null, phase),
  ).commit(1);
}

/**
 * The timeline panel. Rust sends a whole new project for every edit and every step of a drag, so
 * nothing here subscribes to it: only the track headers do, and only to what they show.
 */
export function Timeline() {
  return (
    <div className="flex h-full flex-col bg-timeline">
      <TimelineToolbar />
      <MarkersPanelSlot />
      <MixerSlot />
      <CompoundBreadcrumb />
      <div className="flex min-h-0 flex-1">
        <TimelineLanes />
        {/* F2.81, F2.82: outside the scroller, so the master stays in view with many tracks. */}
        <MasterStrip />
      </div>
      <div className="flex shrink-0 border-t">
        {/* Lines the scrollbar up with the lanes, under the track headers (w-56). */}
        <div className="w-56 shrink-0 border-r bg-panel" />
        <HorizontalScrollbar />
        <div className="w-7 shrink-0 border-l bg-panel" />
      </div>
      <ReplaceMediaHost />
    </div>
  );
}

/** The track headers and the canvas, in one vertical scroller. */
function TimelineLanes() {
  const [selectHeaders] = useState(createHeaderSelector);
  const tracks = useProjectStore((s) => selectHeaders(s.state?.project.tracks ?? EMPTY_TRACKS));
  const mainTrack = useProjectStore((s) => s.state?.project.mainTrack ?? null);
  const trackHeight = useUiStore((s) => s.trackHeight);
  const contentHeight = trackTop(tracks.length, trackHeight) + TRACK_GAP;
  return (
    <div className="flex min-h-0 min-w-0 flex-1 overflow-y-auto">
      <TrackHeaders tracks={tracks} mainTrack={mainTrack} height={contentHeight} trackHeight={trackHeight} />
      <TimelineCanvas contentHeight={contentHeight} />
    </div>
  );
}

/** The "Replace media…" picker, opened from the Edit menu or a clip's context menu (F3.75). */
function ReplaceMediaHost() {
  const clip = useStore(replaceMediaStore, (s) => s.clip);
  // Leaving the editor closes it, so coming back never reopens a picker for an old selection.
  useEffect(() => closeReplaceMedia, []);
  return <ReplaceMediaDialog clip={clip} onClose={closeReplaceMedia} />;
}

/**
 * The horizontal scrollbar under the lanes: a native scroller over an empty spacer as wide as
 * `scrollExtent`, kept in step with the viewport both ways. Like the canvas it reads the vanilla
 * stores directly, so scrolling never re-renders React.
 */
function HorizontalScrollbar() {
  const scrollerRef = useRef<HTMLDivElement>(null);
  const spacerRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const scroller = scrollerRef.current;
    const spacer = spacerRef.current;
    if (!scroller || !spacer) return;
    const duration = () => useProjectStore.getState().state?.project.duration ?? 0;

    // Viewport (or duration, or size) → spacer width and scroll position.
    const sync = () => {
      const { viewport } = timelineViewStore.getState();
      spacer.style.width = `${scrollExtent(duration(), viewport, scroller.clientWidth)}px`;
      const left = viewport.scroll / viewport.flicksPerPixel;
      if (Math.abs(scroller.scrollLeft - left) >= 1) scroller.scrollLeft = left;
    };
    // Scrollbar → viewport. Its own echo of `sync` lands within a pixel and is ignored.
    const onScroll = () => {
      const { viewport } = timelineViewStore.getState();
      if (Math.abs(scroller.scrollLeft - viewport.scroll / viewport.flicksPerPixel) < 1) return;
      const scroll = Math.max(0, Math.round(scroller.scrollLeft * viewport.flicksPerPixel));
      scrollManually({ ...viewport, scroll }, performance.now());
    };
    const onPointerDown = () => holdManualScroll(true, performance.now());
    const onPointerUp = () => holdManualScroll(false, performance.now());

    sync();
    scroller.addEventListener("scroll", onScroll, { passive: true });
    scroller.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("pointerup", onPointerUp);
    window.addEventListener("pointercancel", onPointerUp);
    const unsubscribeView = timelineViewStore.subscribe((s, prev) => {
      if (s.viewport !== prev.viewport || s.width !== prev.width) sync();
    });
    const unsubscribeProject = useProjectStore.subscribe((s, prev) => {
      if (s.state?.project.duration !== prev.state?.project.duration) sync();
    });
    const resize = new ResizeObserver(sync);
    resize.observe(scroller);
    return () => {
      scroller.removeEventListener("scroll", onScroll);
      scroller.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("pointerup", onPointerUp);
      window.removeEventListener("pointercancel", onPointerUp);
      unsubscribeView();
      unsubscribeProject();
      resize.disconnect();
    };
  }, []);

  return (
    <div
      ref={scrollerRef}
      className="min-w-0 flex-1 overflow-x-scroll overflow-y-hidden"
      aria-label={t.timeline.scrollbar}
      data-testid={TIMELINE_SCROLLBAR_TEST_ID}
    >
      <div ref={spacerRef} className="h-px" />
    </div>
  );
}

/** The markers panel, mounted only while open (F2.88, F2.89). */
function MarkersPanelSlot() {
  const open = useUiStore((s) => s.markersPanelOpen);
  return open ? <MarkersPanel /> : null;
}

/** The mixer, mounted only while open (F3.24). */
function MixerSlot() {
  const open = useUiStore((s) => s.mixerOpen);
  return open ? <MixerPanel /> : null;
}

function TimelineToolbar() {
  const addTrack = (kind: TrackKind) => void run(commands.addTrack(kind, null));
  return (
    <div className="flex h-9 shrink-0 items-center gap-1 border-b px-2">
      <AddTrackButton kind="video" label={t.timeline.addVideoTrack} icon={Film} onClick={addTrack} />
      <AddTrackButton kind="audio" label={t.timeline.addAudioTrack} icon={AudioLines} onClick={addTrack} />
      <AddTrackButton kind="text" label={t.timeline.addTextTrack} icon={Type} onClick={addTrack} />
      <div className="mx-1 h-5 w-px bg-border" aria-hidden />
      <ActionButton id="add-text" icon={LetterText} />
      <ActionButton id="add-adjustment-layer" icon={Blend} />
      <ShapeMenu />
      <ActionButton id="record-voiceover" icon={Mic} />
      <div className="mx-1 h-5 w-px bg-border" aria-hidden />
      <ActionButton id="split" icon={Scissors} />
      <ActionButton id="delete" icon={Trash2} />
      <ActionButton id="link-toggle" icon={Link2} />
      <div className="mx-1 h-5 w-px bg-border" aria-hidden />
      <ActionButton id="magnetic" icon={FoldHorizontal} />
      <SnappingToggle />
      <ActionButton id="skimming" icon={ScanEye} />
      <RippleTrimToggle />
      <MarkersToggle />
      <ViewOptionsMenu />
      <div className="ml-auto flex items-center gap-1">
        <MixerToggle />
        <LoudnessButton />
        <div className="mx-1 h-5 w-px bg-border" aria-hidden />
        <ActionButton id="zoom-out" icon={ZoomOut} />
        <ZoomSlider />
        <ActionButton id="zoom-in" icon={ZoomIn} />
        <ActionButton id="zoom-to-fit" icon={Maximize2} />
      </div>
    </div>
  );
}

function AddTrackButton({
  kind,
  label,
  icon: Icon,
  onClick,
}: {
  kind: TrackKind;
  label: string;
  icon: ComponentType<{ className?: string }>;
  onClick: (kind: TrackKind) => void;
}) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          variant="ghost"
          size="sm"
          onClick={() => onClick(kind)}
          aria-label={label}
          data-testid={`timeline-add-track-${kind}`}
        >
          <Plus className="size-3.5" aria-hidden />
          <Icon className="size-3.5" aria-hidden />
        </Button>
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  );
}

/**
 * A toolbar button for a registered action: the same label, shortcut, enabled and checked state
 * as its menu entry.
 */
function ActionButton({ id, icon: Icon }: { id: ActionId; icon: ComponentType<{ className?: string }> }) {
  const ctx = useActionContext();
  const action = getAction(id);
  const checked = action.checked?.(ctx);
  const label = actionTooltip(action, ctx);
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          variant="ghost"
          size="sm"
          aria-label={actionLabel(action, ctx)}
          aria-pressed={checked}
          data-testid={`action-${id}`}
          className={cn(checked && "toggle-on")}
          disabled={!isEnabled(action, ctx)}
          onClick={action.run}
        >
          <Icon className="size-3.5" aria-hidden />
        </Button>
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  );
}

/** The kind icons of the Shape menu, in menu order (`SHAPE_KINDS`). */
const SHAPE_ICONS = {
  rectangle: Square,
  ellipse: Circle,
  arrow: ArrowRight,
  line: Minus,
} as const;

/**
 * F2.75: the Shape menu — one entry per kind, the same actions as Edit → Add shape (design
 * `stickers-shapes.md` §6). The button itself adds nothing.
 */
function ShapeMenu() {
  const ctx = useActionContext();
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          variant="ghost"
          size="sm"
          aria-label={t.timeline.addShape}
          title={t.timeline.addShape}
          data-testid="timeline-add-shape"
        >
          <Square className="size-3.5" aria-hidden />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="min-w-44">
        {SHAPE_KINDS.map((kind) => {
          const action = getAction(SHAPE_ACTION_IDS[kind]);
          const Icon = SHAPE_ICONS[kind];
          return (
            <DropdownMenuItem
              key={kind}
              disabled={!isEnabled(action, ctx)}
              onSelect={action.run}
              data-testid={`timeline-add-shape-${kind}`}
            >
              <Icon aria-hidden />
              {actionLabel(action, ctx)}
            </DropdownMenuItem>
          );
        })}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** F1.45: turns snapping on or off; a UI preference kept across restarts. */
function SnappingToggle() {
  const snapping = useUiStore((s) => s.snapping);
  const setSnapping = useUiStore((s) => s.setSnapping);
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          variant="ghost"
          size="sm"
          aria-pressed={snapping}
          aria-label={t.timeline.snapping}
          className={cn(snapping && "toggle-on")}
          onClick={() => setSnapping(!snapping)}
        >
          <Magnet className="size-3.5" aria-hidden />
        </Button>
      </TooltipTrigger>
      <TooltipContent>{snapping ? t.timeline.snappingOn : t.timeline.snappingOff}</TooltipContent>
    </Tooltip>
  );
}

/** F2.99: while on, dragging a clip edge moves the later clips on its track. */
function RippleTrimToggle() {
  const rippleTrim = useUiStore((s) => s.rippleTrim);
  const setRippleTrim = useUiStore((s) => s.setRippleTrim);
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          variant="ghost"
          size="sm"
          aria-pressed={rippleTrim}
          aria-label={t.timeline.rippleTrim}
          className={cn(rippleTrim && "toggle-on")}
          onClick={() => setRippleTrim(!rippleTrim)}
        >
          <FoldHorizontal className="size-3.5 rotate-90" aria-hidden />
        </Button>
      </TooltipTrigger>
      <TooltipContent>{rippleTrim ? t.timeline.rippleTrimOn : t.timeline.rippleTrimOff}</TooltipContent>
    </Tooltip>
  );
}

/** F2.88/F2.89: shows or hides the markers panel. */
function MarkersToggle() {
  const open = useUiStore((s) => s.markersPanelOpen);
  const setOpen = useUiStore((s) => s.setMarkersPanelOpen);
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          variant="ghost"
          size="sm"
          aria-pressed={open}
          aria-label={t.view.markersPanel}
          className={cn(open && "toggle-on")}
          onClick={() => setOpen(!open)}
        >
          <Flag className="size-3.5" aria-hidden />
        </Button>
      </TooltipTrigger>
      <TooltipContent>{t.view.markersPanel}</TooltipContent>
    </Tooltip>
  );
}

/** F3.24: shows or hides the mixer. */
function MixerToggle() {
  const open = useUiStore((s) => s.mixerOpen);
  const setOpen = useUiStore((s) => s.setMixerOpen);
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          variant="ghost"
          size="sm"
          aria-pressed={open}
          aria-label={t.view.mixer}
          data-testid="mixer-toggle"
          className={cn(open && "toggle-on")}
          onClick={() => setOpen(!open)}
        >
          <SlidersVertical className="size-3.5" aria-hidden />
        </Button>
      </TooltipTrigger>
      <TooltipContent>{t.view.mixer}</TooltipContent>
    </Tooltip>
  );
}

/** F2.93: the track height and thumbnail size preferences, on sliders in a small menu. */
function ViewOptionsMenu() {
  const trackHeight = useUiStore((s) => s.trackHeight);
  const thumbnailSize = useUiStore((s) => s.thumbnailSize);
  const setTrackHeight = useUiStore((s) => s.setTrackHeight);
  const setThumbnailSize = useUiStore((s) => s.setThumbnailSize);
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button variant="ghost" size="sm" aria-label={t.timeline.trackHeight} title={t.timeline.trackHeight}>
          <SlidersHorizontal className="size-3.5" aria-hidden />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="w-56 p-3">
        <DropdownMenuLabel className="px-0">{t.timeline.trackHeight}</DropdownMenuLabel>
        <Slider
          aria-label={t.timeline.trackHeight}
          min={MIN_TRACK_HEIGHT}
          max={MAX_TRACK_HEIGHT}
          step={4}
          value={[trackHeight]}
          onValueChange={([height]) => height !== undefined && setTrackHeight(height)}
        />
        <DropdownMenuSeparator />
        <DropdownMenuLabel className="px-0">{t.timeline.thumbnailSize}</DropdownMenuLabel>
        <Slider
          aria-label={t.timeline.thumbnailSize}
          min={MIN_THUMBNAIL_SIZE * 100}
          max={MAX_THUMBNAIL_SIZE * 100}
          step={5}
          value={[Math.round(thumbnailSize * 100)]}
          onValueChange={([size]) => size !== undefined && setThumbnailSize(size / 100)}
        />
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/**
 * F1.32: the zoom level on a logarithmic slider, anchored at the playhead (or the middle). It
 * re-renders on zoom changes only, never on scroll or playhead moves.
 */
function ZoomSlider() {
  const flicksPerPixel = useStore(timelineViewStore, (s) => s.viewport.flicksPerPixel);
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <div className="w-28 px-1">
          <Slider
            aria-label={t.timeline.zoom}
            className="[&_[data-slot=slider-range]]:bg-cyan [&_[data-slot=slider-thumb]]:border-cyan"
            min={0}
            max={ZOOM_SLIDER_STEPS}
            step={1}
            value={[zoomToSlider(flicksPerPixel)]}
            onValueChange={([position]) => {
              if (position !== undefined) setZoomLevel(sliderToZoom(position));
            }}
          />
        </div>
      </TooltipTrigger>
      <TooltipContent>{t.timeline.zoomHint(modKeyLabel())}</TooltipContent>
    </Tooltip>
  );
}

/**
 * The canvas part. It reads the project, the viewport and the playhead from their stores and
 * redraws when they change, so editing, scrolling, zooming and scrubbing never re-render React.
 */
function TimelineCanvas({ contentHeight }: { contentHeight: number }) {
  const containerRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const playheadRef = useRef<HTMLCanvasElement>(null);
  const dropRef = useRef<DropPreview | null>(null);
  const cutDropRef = useRef<{ track: number; time: number } | null>(null);
  const overlayRef = useRef<PointerOverlay>({ marquee: null, snapLine: null, readout: null });

  // Files from Explorer: one import step, then one add step at the drop position (F1.03).
  const hoveringFiles = useFileDrop(containerRef, (paths, point) => {
    void (async () => {
      const media = await importPathsForPlacement(paths);
      const canvas = canvasRef.current;
      if (media.length === 0 || !canvas) return;
      const preview = previewAt(
        canvas,
        timelineViewStore.getState().viewport,
        media,
        point.x,
        point.y,
        false,
      );
      const placement = (preview && dropPlacement(preview)) ?? { kind: "append" };
      await addMediaClips(media, placement);
    })();
  });

  useEffect(() => {
    const container = containerRef.current;
    const canvas = canvasRef.current;
    const playheadCanvas = playheadRef.current;
    const ctx = canvas?.getContext("2d");
    if (!container || !canvas || !playheadCanvas || !ctx) return;

    let theme: TimelineTheme = readTheme(container);
    let size = { width: 0, height: 0 };
    let frame = 0;
    /** Something other than the playhead changed since the lanes were last drawn. */
    let stale = true;
    const playheadLayer = createPlayheadLayer(playheadCanvas);
    const mediaLookup = createMediaLookup();
    // A fresh timeline starts at the default zoom, scrolled to 0, as before the view was shared.
    setViewport(DEFAULT_VIEWPORT);
    const viewport = () => timelineViewStore.getState().viewport;
    /** Draws the playhead in the next frame, and the lanes only if they are `stale`. */
    const requestFrame = () => {
      frame ||= requestAnimationFrame(draw);
    };
    const requestDraw = () => {
      stale = true;
      requestFrame();
    };
    // Filmstrip tiles and waveforms; a finished load redraws.
    const products = createClipMedia(requestDraw);
    const autoScroll = createAutoScroll();

    const draw = () => {
      frame = 0;
      // While playing, the playhead is extrapolated between ticks and the view follows it
      // (F1.31), so every animation frame looks at it; paused, only changes do.
      const now = performance.now();
      const transport = playheadStore.getState();
      const project = useProjectStore.getState().state?.project;
      const playhead = displayTime(transport, now, project?.duration ?? 0);
      if (transport.state === "playing") {
        const current = viewport();
        // The scrollbar lives outside this effect; its scrolls hold following off too.
        const manual = now - timelineViewStore.getState().manualScrollAt < USER_HOLD_MS;
        const next = manual ? current : autoScroll.follow(current, size.width, playhead, transport.rate, now);
        if (next !== current) setViewport(next);
        requestFrame();
      }
      const moving = playheadLayer.draw({
        x: playheadX(playhead, viewport(), size.width),
        height: size.height,
        theme,
        rate: transport.state === "playing" ? transport.rate : 0,
        now,
      });
      // After a pause its motion settles for a moment.
      if (moving) requestFrame();
      if (!stale) return;
      stale = false;
      const dpr = window.devicePixelRatio;
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      products.beginFrame();
      const selection = selectionStore.getState();
      const selected = new Set(selection.clips);
      const tracks = project?.tracks ?? EMPTY_TRACKS;
      drawTimeline(ctx, {
        ...size,
        ...mediaLookup(project?.media ?? EMPTY_MEDIA),
        tracks,
        mainTrack: project?.mainTrack ?? null,
        markers: project?.markers ?? EMPTY_MARKERS,
        products,
        viewport: viewport(),
        theme,
        trackHeight: useUiStore.getState().trackHeight,
        thumbnailSize: useUiStore.getState().thumbnailSize,
        range: timelineViewStore.getState().range,
        renderCache: shownRenderCache(),
        cutRanges: cutPreviewStore.getState().ranges,
        offlineLabel: t.timeline.offline,
        drop: dropRef.current,
        selected,
        cut: selection.cut?.clip ?? null,
        cutDrop: cutDropRef.current,
        gap: locateGap(tracks, selection.gap),
        marquee: overlayRef.current.marquee,
        snapLine: overlayRef.current.snapLine,
        readout: overlayRef.current.readout,
        keyframes: keyframeMarks(tracks, selected, keyframeSelectionStore.getState().marks),
        durationText: formatClipDuration,
      });
      products.endFrame();
    };

    const resize = new ResizeObserver(([entry]) => {
      if (!entry) return;
      const dpr = window.devicePixelRatio;
      size = { width: entry.contentRect.width, height: entry.contentRect.height };
      canvas.width = Math.round(size.width * dpr);
      canvas.height = Math.round(size.height * dpr);
      setLaneWidth(size.width);
      theme = readTheme(container);
      requestDraw();
    });
    resize.observe(container);
    const applyTheme = () => {
      theme = readTheme(container);
      requestDraw();
    };
    const unsubscribeTheme = useThemeStore.subscribe(applyTheme);
    // A theme's font loads on first use; the labels drawn before that used a fallback.
    const fonts = document.fonts as FontFaceSet | undefined; // jsdom has none
    fonts?.addEventListener("loadingdone", requestDraw);

    // The time and the motion are drawn; a new seek generation or loop flag alone needs no redraw.
    // F1.55: hovering shows that frame in the preview while paused; never during a drag.
    const skimmer = createTimelineSkimmer();
    const onSkimMove = (event: PointerEvent) => {
      if (event.buttons !== 0 || canvas.hasPointerCapture(event.pointerId)) {
        skimmer.leave();
        return;
      }
      skimmer.hover(xToTime(event.clientX - canvas.getBoundingClientRect().left, viewport()));
    };
    const onSkimLeave = () => skimmer.leave();
    canvas.addEventListener("pointermove", onSkimMove);
    canvas.addEventListener("pointerleave", onSkimLeave);
    canvas.addEventListener("pointerdown", onSkimLeave);
    window.addEventListener("blur", onSkimLeave);
    // What the strip on the ruler says under the pointer, in words.
    const onHintMove = (event: PointerEvent) => {
      const rect = canvas.getBoundingClientRect();
      const { ranges, stale } = shownRenderCache();
      const state =
        event.buttons === 0 && event.clientY - rect.top < RULER_HEIGHT
          ? cacheStateAt(ranges, viewport(), size.width, event.clientX - rect.left)
          : null;
      const hint = state === null ? "" : t.timeline.renderCache[state];
      const title = hint && stale ? t.timeline.renderCache.stale(hint) : hint;
      if (canvas.title !== title) canvas.title = title;
    };
    canvas.addEventListener("pointermove", onHintMove);
    const unsubscribeSkimming = useUiStore.subscribe((s, prev) => {
      if (!s.skimming && prev.skimming) skimmer.leave();
    });

    const unsubscribeProject = useProjectStore.subscribe((s, prev) => {
      if (s.state?.project !== prev.state?.project) requestDraw();
    });
    const unsubscribePlayhead = playheadStore.subscribe((s, prev) => {
      if (s.time !== prev.time || s.state !== prev.state || s.rate !== prev.rate) requestFrame();
      // Play and a target change clear the skim in the engine.
      if ((s.state === "playing" && prev.state !== "playing") || (s.source !== null && prev.source === null))
        skimmer.reset();
    });
    const unsubscribeSelection = selectionStore.subscribe(requestDraw);
    const unsubscribeKeyframes = keyframeSelectionStore.subscribe(requestDraw);
    const unsubscribeView = timelineViewStore.subscribe(requestDraw);
    const unsubscribeRenderCache = renderCacheStore.subscribe(requestDraw);
    const unsubscribeCuts = cutPreviewStore.subscribe(requestDraw);
    // Track height and thumbnail size are preferences; changing them only redraws (F2.93).
    const unsubscribeUi = useUiStore.subscribe((s, prev) => {
      if (s.trackHeight !== prev.trackHeight || s.thumbnailSize !== prev.thumbnailSize) requestDraw();
    });

    // Media dragged from the media panel: follow the pointer with a drop preview.
    const unsubscribeDrag = mediaDragStore.subscribe(({ drag }) => {
      const next = drag ? previewAt(canvas, viewport(), drag.media, drag.x, drag.y, drag.alt) : null;
      if (next === null && dropRef.current === null) return;
      dropRef.current = next;
      requestDraw();
    });
    const unregisterDrop = registerDropZone((drag) => {
      const preview = previewAt(canvas, viewport(), drag.media, drag.x, drag.y, drag.alt);
      dropRef.current = null;
      requestDraw();
      if (!preview) return false;
      const placement = dropPlacement(preview);
      if (placement) void addMediaClips(drag.media, placement);
      return true;
    });

    // Filter and Adjust tiles from the library (task 0540): onto a clip, or empty space.
    const unregisterEffectDrop = registerEffectDropZone((drag) => dropLook(canvas, viewport(), drag));
    // Transition tiles (task 0550): the cut nearest the pointer on a video lane lights up.
    const unsubscribeEffectDrag = effectDragStore.subscribe(({ drag }) => {
      const cut = drag?.kind === "transition" ? cutUnder(canvas, viewport(), drag.x, drag.y) : null;
      const next = cut ? { track: cut.track, time: cut.time } : null;
      const current = cutDropRef.current;
      if (next?.track === current?.track && next?.time === current?.time) return;
      cutDropRef.current = next;
      requestDraw();
    });
    const unregisterTransitionDrop = registerEffectDropZone((drag) => {
      if (drag.kind !== "transition") return false;
      cutDropRef.current = null;
      requestDraw();
      const cut = cutUnder(canvas, viewport(), drag.x, drag.y);
      if (!cut) return false;
      applyTransition(cut.left.id, drag.effectId);
      return true;
    });

    const onWheel = (event: WheelEvent) => {
      const zoom = isZoomWheel(event);
      if (zoom || event.deltaX !== 0 || event.shiftKey) autoScroll.scrolled(performance.now());
      if (zoom) {
        event.preventDefault();
        const x = event.clientX - canvas.getBoundingClientRect().left;
        setViewport(zoomAt(viewport(), Math.exp(event.deltaY * 0.002), x));
      } else if (event.deltaX !== 0 || event.shiftKey) {
        event.preventDefault();
        setViewport(scrollBy(viewport(), event.deltaX || event.deltaY));
      }
      // Plain vertical wheel scrolls the track list.
    };
    canvas.addEventListener("wheel", onWheel, { passive: false });
    // A drag on the timeline (seek, move, trim, marquee) holds auto-scroll off until release.
    const onPointerDown = () => autoScroll.pointerDown();
    const onPointerUp = () => autoScroll.pointerUp();
    canvas.addEventListener("pointerdown", onPointerDown);
    canvas.addEventListener("pointerup", onPointerUp);
    canvas.addEventListener("pointercancel", onPointerUp);
    canvas.addEventListener("lostpointercapture", onPointerUp);

    // F2.02: a double-click on a title opens the docked editor below the preview; one on a
    // clip's volume line resets the volume to 100 %; one on a compound clip opens it (F2.90).
    const onDoubleClick = (event: MouseEvent) => {
      const rect = canvas.getBoundingClientRect();
      const tracks = useProjectStore.getState().state?.project.tracks ?? [];
      const x = event.clientX - rect.left;
      const y = event.clientY - rect.top;
      const trackHeight = useUiStore.getState().trackHeight;
      // Transition blocks win over the volume line, as they do on press.
      const block = transitionHit(x, y, tracks, viewport(), trackHeight);
      const point = block ? null : volumePointHit(x, y, tracks, viewport(), trackHeight);
      if (point) return;
      const line = block ? null : volumeLineHit(x, y, tracks, viewport(), trackHeight);
      if (line) {
        if (!line.locked && !line.animated) resetVolume(line.clip, line.gain);
        return;
      }
      const hit = hitTest(x, y, tracks, viewport(), trackHeight);
      if (hit.kind !== "clip") return;
      editTextClip(tracks, hit.clip.id);
      // Opening pauses, which would spoil a voiceover take.
      if (!useUiStore.getState().recording) void openCompoundClip(hit.clip.id);
    };
    canvas.addEventListener("dblclick", onDoubleClick);

    const detachPointer = attachPointerInteraction(canvas, {
      viewport,
      overlay: overlayRef.current,
      requestDraw,
    });

    return () => {
      cancelAnimationFrame(frame);
      resize.disconnect();
      skimmer.leave();
      canvas.removeEventListener("pointermove", onSkimMove);
      canvas.removeEventListener("pointerleave", onSkimLeave);
      canvas.removeEventListener("pointerdown", onSkimLeave);
      window.removeEventListener("blur", onSkimLeave);
      canvas.removeEventListener("pointermove", onHintMove);
      unsubscribeSkimming();
      unsubscribeProject();
      unsubscribePlayhead();
      unsubscribeTheme();
      fonts?.removeEventListener("loadingdone", requestDraw);
      unsubscribeSelection();
      unsubscribeKeyframes();
      unsubscribeView();
      unsubscribeRenderCache();
      unsubscribeCuts();
      unsubscribeUi();
      products.clear();
      detachPointer();
      unsubscribeDrag();
      unregisterDrop();
      unregisterEffectDrop();
      unsubscribeEffectDrag();
      unregisterTransitionDrop();
      canvas.removeEventListener("wheel", onWheel);
      canvas.removeEventListener("dblclick", onDoubleClick);
      canvas.removeEventListener("pointerdown", onPointerDown);
      canvas.removeEventListener("pointerup", onPointerUp);
      canvas.removeEventListener("pointercancel", onPointerUp);
      canvas.removeEventListener("lostpointercapture", onPointerUp);
    };
  }, []);

  const hitAt = (clientX: number, clientY: number): Hit | null => {
    const canvas = canvasRef.current;
    if (!canvas) return null;
    const rect = canvas.getBoundingClientRect();
    const tracks = useProjectStore.getState().state?.project.tracks ?? [];
    return hitTest(
      clientX - rect.left,
      clientY - rect.top,
      tracks,
      timelineViewStore.getState().viewport,
      useUiStore.getState().trackHeight,
    );
  };

  /** The keyframe diamond of a selected clip under the client point (F2.58). */
  const keyframeAt = (clientX: number, clientY: number) => {
    const canvas = canvasRef.current;
    if (!canvas) return null;
    const rect = canvas.getBoundingClientRect();
    return keyframeHit(
      clientX - rect.left,
      clientY - rect.top,
      useProjectStore.getState().state?.project.tracks ?? [],
      new Set(selectionStore.getState().clips),
      timelineViewStore.getState().viewport,
      useUiStore.getState().trackHeight,
    );
  };

  /** The volume keyframe point under the client point (F2.80). */
  const volumePointAt = (clientX: number, clientY: number) => {
    const canvas = canvasRef.current;
    if (!canvas) return null;
    const rect = canvas.getBoundingClientRect();
    return volumePointHit(
      clientX - rect.left,
      clientY - rect.top,
      useProjectStore.getState().state?.project.tracks ?? [],
      timelineViewStore.getState().viewport,
      useUiStore.getState().trackHeight,
    );
  };

  return (
    <ClipContextMenu hitAt={hitAt} keyframeAt={keyframeAt} volumePointAt={volumePointAt}>
      <div
        ref={containerRef}
        className={cn("relative min-w-0 flex-1", hoveringFiles && "ring-2 ring-primary ring-inset")}
        style={{ minHeight: contentHeight }}
      >
        <canvas
          ref={canvasRef}
          className="absolute inset-0 size-full"
          data-testid={TIMELINE_CANVAS_TEST_ID}
        />
        <div className="pointer-events-none absolute inset-0 overflow-hidden" aria-hidden>
          <canvas ref={playheadRef} className="absolute top-0 left-0" />
        </div>
        {hoveringFiles && (
          <div className="pointer-events-none absolute inset-x-0 top-8 flex justify-center">
            <span className="rounded-md bg-popover px-2 py-1 text-xs font-medium text-primary shadow-md">
              {t.timeline.dropFiles}
            </span>
          </div>
        )}
      </div>
    </ClipContextMenu>
  );
}

/**
 * A filter, `adjust` or effect tile released at the drag's client point: a clip under it takes
 * the look or adds the effect to its stack; empty lane space, the space below the lanes or the
 * ruler gets an adjustment clip (an effect segment) there (F2.34, F2.40). `false` when the point
 * is not over the canvas or the package does not go on clips.
 */
function dropLook(canvas: HTMLCanvasElement, viewport: Viewport, drag: EffectDrag): boolean {
  const look = isLookKind(drag.kind) ? drag.kind : null;
  if (look === null && drag.kind !== STACK_KIND) return false;
  const rect = canvas.getBoundingClientRect();
  const x = drag.x - rect.left;
  const y = drag.y - rect.top;
  if (x < 0 || y < 0 || x >= rect.width || y >= rect.height) return false;
  const project = useProjectStore.getState().state?.project;
  if (!project) return false;
  const hit = hitTest(x, y, project.tracks, viewport, useUiStore.getState().trackHeight);
  const lane = hit.kind === "clip" || hit.kind === "lane" ? hit.track : null;
  const track = lane === null ? null : (project.tracks[lane] ?? null);
  const clip = hit.kind === "clip" ? track?.clips.find((item) => item.id === hit.clip.id) : undefined;
  const start = toFrameGrid(xToTime(x, viewport), frameDuration(project.settings.frameRate));
  const action = lookDrop(clip ? { kind: "clip", clip } : { kind: "empty", track }, project.tracks, start);
  if (action?.kind === "addEffect") {
    if (look === null) void applyEffect(action.clips, drag.effectId);
    else applyLookPackage(action.clips, drag.effectId, look);
  } else if (action?.kind === "addAdjustmentClip")
    void addAdjustmentLayer(drag.effectId, action.start, action.track);
  return true;
}

/** The cut a transition tile at client (`clientX`, `clientY`) lands on; `null` off the canvas. */
function cutUnder(canvas: HTMLCanvasElement, viewport: Viewport, clientX: number, clientY: number) {
  const rect = canvas.getBoundingClientRect();
  const x = clientX - rect.left;
  const y = clientY - rect.top;
  if (x < 0 || y < 0 || x >= rect.width || y >= rect.height) return null;
  const tracks = useProjectStore.getState().state?.project.tracks ?? [];
  return cutDropTarget(x, y, tracks, viewport, useUiStore.getState().trackHeight);
}

/**
 * The drop preview for `media` with the pointer at client (`clientX`, `clientY`), from the current
 * project; `null` outside the lanes.
 */
function previewAt(
  canvas: HTMLCanvasElement,
  viewport: Viewport,
  media: readonly MediaId[],
  clientX: number,
  clientY: number,
  alt: boolean,
): DropPreview | null {
  const rect = canvas.getBoundingClientRect();
  const x = clientX - rect.left;
  const y = clientY - rect.top;
  if (x < 0 || y < 0 || x >= rect.width || y >= rect.height) return null;
  const project = useProjectStore.getState().state?.project;
  if (!project) return null;
  const items = media.flatMap((id) => project.media.find((item) => item.id === id) ?? []);
  if (items.length === 0) return null;
  return dropPreview({
    x,
    y,
    tracks: project.tracks,
    mainTrack: project.mainTrack,
    magnetic: project.magnetic,
    viewport,
    playhead: playheadStore.getState().time,
    frame: frameDuration(project.settings.frameRate),
    payload: dropPayload(items),
    snapping: useUiStore.getState().snapping && !alt,
    trackHeight: useUiStore.getState().trackHeight,
    markers: project.markers.map((marker) => marker.time),
  });
}
