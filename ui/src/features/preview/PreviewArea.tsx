import {
  ArrowLeft,
  ChevronDown,
  Columns2,
  Maximize,
  Minimize,
  Pause,
  Play,
  Repeat,
  SkipBack,
} from "lucide-react";
import { type ReactNode, type RefObject, useEffect, useRef, useState } from "react";
import { useStore } from "zustand";

import { commands, type FrameRate, type MediaId, type PreviewZoom } from "@/bindings";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuShortcut,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import {
  type ActionId,
  actionLabel,
  actionTooltip,
  getAction,
  isEnabled,
  shortcutLabel,
  useActionContext,
} from "@/features/editor/actions";
import { savePreferences, usePreferencesStore } from "@/features/preferences/preferencesStore";
import { TextEditDock } from "@/features/text/TextEditDock";
import { t } from "@/i18n";
import { mediaUrl } from "@/ipc/media";
import { watchDevicePixelRatio } from "@/lib/pixelRatio";
import { isMac } from "@/lib/platform";
import { formatTimecode } from "@/lib/time";
import { cn } from "@/lib/utils";
import { run, useAppStore } from "@/stores/appStore";
import { playheadStore } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { useProxyStore } from "@/stores/proxyStore";

import { attachNativeInput } from "./nativeInput";
import { usePreviewOccluder } from "./occlusion";
import { attachPreviewPointer } from "./pointer";
import {
  CANVAS_GUIDES,
  QUALITIES,
  reportPreviewAreaSize,
  setCanvasGuide,
  setPreviewQuality,
  setPreviewZoom,
  usePreviewStore,
} from "./previewStore";
import { FIT, ZOOM_LEVELS } from "./previewView";

/** Frames mode only: upper bound on how often the UI pulls a frame. */
const FRAME_INTERVAL_MS = 1000 / 30;

/**
 * The preview panel: the picture, a source-preview bar and the transport bar. In full screen
 * (F1.63) it covers the whole webview above the editor panels, which stay mounted underneath, so
 * leaving full screen shows the layout exactly as it was; the native preview follows the slot's
 * new rectangle.
 */
export function PreviewArea() {
  const mode = useAppStore((s) => s.info?.previewMode);
  const fullScreen = usePreviewStore((s) => s.fullScreen);
  const pictureRef = useRef<HTMLDivElement>(null);
  usePreviewPointer(pictureRef);

  return (
    <div
      className={cn("flex h-full flex-col", fullScreen ? "fixed inset-0 z-40 bg-background" : "bg-panel")}
      data-testid="preview-area"
      data-full-screen={fullScreen || undefined}
    >
      <SourceBar />
      {/* The picture box, inset from the panel edge: a thin frame and a soft dark shadow (box shadows, so the slot keeps the box's exact rect) outside
          the slot, so the native preview (which covers the slot) never hides them. */}
      <div
        ref={pictureRef}
        className="relative mx-(--picture-inset) mt-(--picture-inset) min-h-0 flex-1 bg-preview-bg shadow-[0_0_0_1px_var(--border),0_10px_30px_var(--panel-shadow)]"
      >
        {mode === "native" && <NativePreviewSlot picture={pictureRef} />}
        {mode === "frames" && <FramePreview />}
        {mode === "unavailable" && <PreviewMessage text={t.preview.unavailable} />}
        {mode === undefined && <PreviewMessage text={t.preview.loading} />}
      </div>
      {/* Below the picture, never over it: the slot shrinks while a title is edited (F2.02). */}
      <TextEditDock />
      <TransportBar />
    </div>
  );
}

function PreviewMessage({ text }: { text: string }) {
  return <div className="flex size-full items-center justify-center text-muted-foreground">{text}</div>;
}

/**
 * Pointer input over the picture (`pointer.ts`): select, move, scale and rotate layers while
 * paused, Ctrl+wheel zoom and drag-to-pan while zoomed. On macOS the native view lets pointer
 * input through (`hitTest:` returns nil); on Windows the native window captures the mouse and
 * `nativeInput.ts` re-dispatches it as DOM events on the slot (ADR-0005 amendment 2026-12-15).
 */
function usePreviewPointer(ref: RefObject<HTMLDivElement | null>) {
  useEffect(() => {
    const element = ref.current;
    return element ? attachPreviewPointer(element) : undefined;
  }, [ref]);
}

/**
 * Windows and macOS: an empty slot. A native GPU window (Windows) or Metal view (macOS) sits on
 * top of it, so nothing in the DOM may be drawn here. We report where the slot is, in physical pixels, and request visibility. The native
 * preview starts hidden and shows only while visibility is requested and the rect is non-empty
 * (ADR-0005 §3), so mounting reports the rect first, then requests visible; unmounting hides it.
 * This is the only place that calls `setPreviewVisible`: overlays register through
 * `usePreviewOccluder` and the preview is hidden while any is open.
 */
function NativePreviewSlot({ picture }: { picture: RefObject<HTMLDivElement | null> }) {
  const ref = useRef<HTMLDivElement>(null);
  const occluded = useAppStore((s) => s.previewOccluders > 0);

  // Windows: the native window takes the mouse; its input arrives as `preview-pointer` events.
  useEffect(() => {
    const slot = ref.current;
    const element = picture.current;
    if (!slot || !element || isMac()) return;
    return attachNativeInput(slot, element);
  }, [picture]);

  useEffect(() => {
    const element = ref.current;
    if (!element) return;
    let reportedRatio = 0;
    const report = () => {
      const dpr = window.devicePixelRatio;
      reportedRatio = dpr;
      const box = element.getBoundingClientRect();
      const rect = {
        x: Math.round(box.left * dpr),
        y: Math.round(box.top * dpr),
        width: Math.max(0, Math.round(box.width * dpr)),
        height: Math.max(0, Math.round(box.height * dpr)),
      };
      reportPreviewAreaSize(rect);
      void commands.setPreviewRect(rect);
    };
    const observer = new ResizeObserver(report);
    observer.observe(element);
    // Panel resizes move the slot without changing its size; window resizes (also entering and
    // leaving full screen) change DPR or layout.
    window.addEventListener("resize", report);
    // Another display's scale changes the physical rect; macOS fires no `resize` for it.
    const stopRatio = watchDevicePixelRatio(() => {
      if (window.devicePixelRatio !== reportedRatio) report();
    });
    report();
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", report);
      stopRatio();
      void commands.setPreviewVisible(false);
    };
  }, []);

  // Declared after the rect effect, so on mount the rect is reported before visibility.
  useEffect(() => {
    void commands.setPreviewVisible(!occluded);
  }, [occluded]);

  return <div ref={ref} className="absolute inset-0" />;
}

/**
 * `frames` mode (the macOS fallback when the native view cannot be created, ADR-0010; the legacy
 * Linux build): pulls rendered frames over `media://` and paints them.
 */
function FramePreview() {
  const canvasRef = useRef<HTMLCanvasElement>(null);

  useEffect(() => {
    const canvas = canvasRef.current;
    const ctx = canvas?.getContext("2d");
    if (!canvas || !ctx) return;

    let stopped = false;
    let timer = 0;

    const pull = async () => {
      if (stopped) return;
      const started = performance.now();
      const dpr = window.devicePixelRatio;
      const width = Math.max(1, Math.round(canvas.clientWidth * dpr));
      const height = Math.max(1, Math.round(canvas.clientHeight * dpr));
      try {
        const response = await fetch(mediaUrl(`preview/frame?w=${width}&h=${height}`));
        if (response.ok) {
          const buffer = await response.arrayBuffer();
          const header = new DataView(buffer, 0, 8);
          const frameWidth = header.getUint32(0, true);
          const frameHeight = header.getUint32(4, true);
          const pixels = new Uint8ClampedArray(buffer, 8, frameWidth * frameHeight * 4);
          if (canvas.width !== frameWidth || canvas.height !== frameHeight) {
            canvas.width = frameWidth;
            canvas.height = frameHeight;
          }
          ctx.putImageData(new ImageData(pixels, frameWidth, frameHeight), 0, 0);
        }
      } catch {
        // The next pull retries; a dev-only preview should not spam errors.
      }
      const wait = Math.max(0, FRAME_INTERVAL_MS - (performance.now() - started));
      timer = window.setTimeout(() => void pull(), document.hidden ? 500 : wait);
    };
    void pull();

    return () => {
      stopped = true;
      window.clearTimeout(timer);
    };
  }, []);

  return <canvas ref={canvasRef} className="absolute inset-0 size-full" />;
}

const DEFAULT_RATE: FrameRate = { num: 30, den: 1 };

/** The media item playing on its own (F1.17), with its name, length and frame rate. */
function useSourceMedia() {
  const id = useStore(playheadStore, (s) => s.source?.media ?? null);
  const media = useProjectStore((s) =>
    id === null ? undefined : s.state?.project.media.find((item) => item.id === id),
  );
  return id === null ? null : { id, media };
}

/**
 * F1.17: while a media item plays on its own, a bar above the picture names it and leads back to
 * the timeline (Esc). Above the picture, not over it: nothing in the DOM may cover the preview.
 */
function SourceBar() {
  const source = useSourceMedia();
  const ctx = useActionContext();
  if (!source) return null;
  const back = getAction("back-to-timeline");
  const name = source.media?.fileName ?? t.preview.source.unknown;
  return (
    <div
      className="flex h-8 shrink-0 items-center justify-between gap-2 border-b bg-accent px-3 text-sm"
      role="status"
    >
      <span className="truncate font-medium text-primary">{t.preview.source.previewing(name)}</span>
      <Button
        variant="ghost"
        size="sm"
        title={actionTooltip(back, ctx)}
        disabled={!isEnabled(back, ctx)}
        onClick={back.run}
      >
        <ArrowLeft className="size-3.5" aria-hidden />
        {actionLabel(back, ctx)}
      </Button>
    </div>
  );
}

/**
 * F1.59: playhead / timeline timecode (media time / length in a source preview), Play from start
 * and the Play button,
 * preview zoom and quality, the loop toggle (F1.67) and full screen. The buttons run the
 * registered actions, so they share labels, shortcuts and enabled state with the menu. Tooltips
 * open below the bar, never over the native preview above it; the menus hide the preview.
 */
function TransportBar() {
  const projectRate = useProjectStore((s) => s.state?.project.settings.frameRate ?? DEFAULT_RATE);
  const timelineLength = useProjectStore((s) => s.state?.project.duration ?? 0);
  const source = useSourceMedia();
  const ctx = useActionContext();
  const play = getAction("play-pause");
  const playFromStart = getAction("play-from-start");
  const loop = getAction("loop");
  const fullScreen = getAction("full-screen");
  const compare = getAction("compare");
  const rate = source ? (source.media?.frameRate ?? projectRate) : projectRate;
  const length = source ? (source.media?.duration ?? null) : timelineLength;

  return (
    <div className="grid h-14 shrink-0 grid-cols-[1fr_auto_1fr] items-center gap-3 px-3">
      <span className="flex items-center gap-1.5 font-mono text-sm tabular-nums">
        <PlayheadTimecode rate={rate} source={source?.id ?? null} />
        {length !== null && (
          <>
            <span className="text-muted-foreground" aria-hidden>
              {t.preview.timecodeOf}
            </span>
            <span className="text-muted-foreground" data-testid="timeline-length">
              {formatTimecode(length, rate)}
            </span>
          </>
        )}
        <ProxyBadge />
      </span>
      <div className="flex items-center gap-1">
        <TransportButton
          testId="action-play-from-start"
          label={actionLabel(playFromStart, ctx)}
          tooltip={actionTooltip(playFromStart, ctx)}
          disabled={!isEnabled(playFromStart, ctx)}
          onClick={playFromStart.run}
          variant="ghost"
        >
          <SkipBack className="size-4" aria-hidden />
        </TransportButton>
        <TransportButton
          testId="action-play-pause"
          label={actionLabel(play, ctx)}
          tooltip={actionTooltip(play, ctx)}
          disabled={!isEnabled(play, ctx)}
          onClick={play.run}
          variant="hero"
        >
          {ctx.playing ? <Pause className="size-4" aria-hidden /> : <Play className="size-4" aria-hidden />}
        </TransportButton>
      </div>
      <div className="flex items-center justify-end gap-1">
        <ZoomMenu />
        <QualityMenu />
        <GuidesMenu />
        <TransportButton
          testId="action-compare"
          label={actionLabel(compare, ctx)}
          tooltip={actionTooltip(compare, ctx)}
          disabled={!isEnabled(compare, ctx)}
          onClick={compare.run}
          pressed={ctx.compare}
          variant="ghost"
        >
          <Columns2 className="size-4" aria-hidden />
        </TransportButton>
        <TransportButton
          testId="action-loop"
          label={actionLabel(loop, ctx)}
          tooltip={actionTooltip(loop, ctx)}
          disabled={!isEnabled(loop, ctx)}
          onClick={loop.run}
          pressed={ctx.looping}
          variant="ghost"
        >
          <Repeat className="size-4" aria-hidden />
        </TransportButton>
        <TransportButton
          testId="action-full-screen"
          label={actionLabel(fullScreen, ctx)}
          tooltip={actionTooltip(fullScreen, ctx)}
          disabled={!isEnabled(fullScreen, ctx)}
          onClick={fullScreen.run}
          pressed={ctx.fullScreen}
          variant="ghost"
        >
          {ctx.fullScreen ? (
            <Minimize className="size-4" aria-hidden />
          ) : (
            <Maximize className="size-4" aria-hidden />
          )}
        </TransportButton>
      </div>
    </div>
  );
}

function TransportButton({
  testId,
  label,
  tooltip,
  disabled,
  onClick,
  pressed,
  variant,
  children,
}: {
  testId: string;
  label: string;
  tooltip: string;
  disabled: boolean;
  onClick: () => void;
  pressed?: boolean;
  /** `hero`: the Play button, a 40px round button with the hero gradient (task 1340). */
  variant: "hero" | "ghost";
  children: ReactNode;
}) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          variant={variant === "hero" ? "default" : "ghost"}
          size={variant === "hero" ? "icon-lg" : "icon"}
          aria-label={label}
          aria-pressed={pressed}
          data-testid={testId}
          className={cn(
            variant === "hero" && "hero-play hover:brightness-105 disabled:shadow-none",
            pressed && "toggle-on",
          )}
          disabled={disabled}
          onClick={onClick}
        >
          {children}
        </Button>
      </TooltipTrigger>
      <TooltipContent side="bottom" avoidCollisions={false}>
        {tooltip}
      </TooltipContent>
    </Tooltip>
  );
}

function zoomText(zoom: PreviewZoom): string {
  return zoom.kind === "fit" ? t.preview.zoom.fit : t.preview.zoom.percent(zoom.percent);
}

/** A dropdown of the transport bar. It hides the native preview while open (ADR-0005). */
function BarMenu({ label, text, children }: { label: string; text: string; children: ReactNode }) {
  const [open, setOpen] = useState(false);
  usePreviewOccluder(open);
  return (
    <DropdownMenu open={open} onOpenChange={setOpen}>
      <DropdownMenuTrigger asChild>
        <Button variant="ghost" size="sm" aria-label={label} title={label}>
          <span className="tabular-nums">{text}</span>
          <ChevronDown className="size-3.5" aria-hidden />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="min-w-44">
        {children}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** A menu entry that runs a registered action, with its shortcut. */
function ActionMenuItem({ id }: { id: ActionId }) {
  const ctx = useActionContext();
  const action = getAction(id);
  const shortcut = shortcutLabel(action);
  return (
    <DropdownMenuItem disabled={!isEnabled(action, ctx)} onSelect={action.run}>
      {actionLabel(action, ctx)}
      {shortcut && <DropdownMenuShortcut>{shortcut}</DropdownMenuShortcut>}
    </DropdownMenuItem>
  );
}

/** F1.62: Fit, the zoom levels, and the zoom steps. */
function ZoomMenu() {
  const zoom = usePreviewStore((s) => s.zoom);
  const text = zoomText(zoom);
  const isLevel = (percent: number) => zoom.kind === "percent" && zoom.percent === percent;
  return (
    <BarMenu label={t.preview.zoom.menu(text)} text={text}>
      <DropdownMenuCheckboxItem checked={zoom.kind === "fit"} onSelect={() => setPreviewZoom(FIT)}>
        {t.preview.zoom.fit}
        <DropdownMenuShortcut>{shortcutLabel(getAction("preview-zoom-fit"))}</DropdownMenuShortcut>
      </DropdownMenuCheckboxItem>
      {ZOOM_LEVELS.map((percent) => (
        <DropdownMenuCheckboxItem
          key={percent}
          checked={isLevel(percent)}
          onSelect={() => setPreviewZoom({ kind: "percent", percent })}
        >
          {t.preview.zoom.percent(percent)}
        </DropdownMenuCheckboxItem>
      ))}
      <DropdownMenuSeparator />
      <ActionMenuItem id="preview-zoom-in" />
      <ActionMenuItem id="preview-zoom-out" />
    </BarMenu>
  );
}

/** Shown while the picture has at least one layer drawn from a proxy (`performance.md` §2). */
function ProxyBadge() {
  const shown = useProxyStore((s) => s.layers > 0);
  if (!shown) return null;
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span
          tabIndex={0}
          data-testid="preview-proxy-badge"
          className="rounded-sm bg-accent px-1.5 font-sans text-xs leading-5 text-primary outline-none focus-visible:ring-2 focus-visible:ring-ring"
        >
          {t.preview.proxyBadge}
        </span>
      </TooltipTrigger>
      <TooltipContent side="bottom" avoidCollisions={false}>
        {t.preview.proxyHint}
      </TooltipContent>
    </Tooltip>
  );
}

/** The quick toggle of the `useProxies` preference; saved at once. */
function UseProxiesItem() {
  const preferences = usePreferencesStore((s) => s.preferences);
  return (
    <DropdownMenuCheckboxItem
      checked={preferences?.useProxies ?? false}
      disabled={preferences === null}
      data-testid="preview-use-proxies"
      onSelect={() => {
        if (preferences) void run(savePreferences({ ...preferences, useProxies: !preferences.useProxies }));
      }}
    >
      {t.preview.useProxies}
    </DropdownMenuCheckboxItem>
  );
}

/** F1.61: Full, Half, Quarter (remembered on this computer), and whether proxies are used. */
function QualityMenu() {
  const quality = usePreviewStore((s) => s.quality);
  const text = t.preview.quality.levels[quality];
  return (
    <BarMenu label={t.preview.quality.menu(text)} text={text}>
      {QUALITIES.map((level) => (
        <DropdownMenuCheckboxItem
          key={level}
          checked={quality === level}
          onSelect={() => setPreviewQuality(level)}
        >
          {t.preview.quality.levels[level]}
        </DropdownMenuCheckboxItem>
      ))}
      <DropdownMenuSeparator />
      <p className="max-w-56 px-2 py-1 text-xs text-muted-foreground">{t.preview.quality.hint}</p>
      <DropdownMenuSeparator />
      <UseProxiesItem />
      <p className="max-w-56 px-2 py-1 text-xs text-muted-foreground">{t.preview.useProxiesHint}</p>
    </BarMenu>
  );
}

/** F2.71: canvas guides over the preview (never exported); remembered on this computer. */
function GuidesMenu() {
  const guides = usePreviewStore((s) => s.guides);
  const count = CANVAS_GUIDES.filter((key) => guides[key]).length;
  return (
    <BarMenu
      label={t.preview.guides.menu}
      text={count > 0 ? t.preview.guides.on(count) : t.preview.guides.button}
    >
      {CANVAS_GUIDES.map((key) => (
        <DropdownMenuCheckboxItem
          key={key}
          checked={guides[key]}
          data-testid={`preview-guide-${key}`}
          onSelect={(event) => {
            // Several guides are often wanted at once: keep the menu open.
            event.preventDefault();
            setCanvasGuide(key, !guides[key]);
          }}
        >
          {t.preview.guides.kinds[key]}
        </DropdownMenuCheckboxItem>
      ))}
      <DropdownMenuSeparator />
      <p className="max-w-56 px-2 py-1 text-xs text-muted-foreground">{t.preview.guides.hint}</p>
    </BarMenu>
  );
}

/**
 * The playhead timecode (media time in a source preview). Written straight into the DOM from a
 * store subscription, so playback ticks (up to 60 Hz) never re-render React; the text changes
 * once per frame at most.
 */
function PlayheadTimecode({ rate, source }: { rate: FrameRate; source: MediaId | null }) {
  const ref = useRef<HTMLSpanElement>(null);

  useEffect(() => {
    const element = ref.current;
    if (!element) return;
    const show = (s: ReturnType<typeof playheadStore.getState>) => {
      const time = source !== null && s.source?.media === source ? s.source.time : s.time;
      const text = formatTimecode(time, rate);
      if (element.textContent !== text) element.textContent = text;
    };
    show(playheadStore.getState());
    return playheadStore.subscribe(show);
  }, [rate, source]);

  return <span ref={ref} className="text-primary-text" data-testid="playhead-timecode" />;
}
