/**
 * The preview overlay and layout (preview-manipulation.md §6): what the engine draws over the
 * paused picture, and what the UI hit-tests against.
 *
 * - `setPreviewOverlay` (fire-and-forget) carries the selection, the snapping guides of the
 *   current move, `devicePixelRatio`, the canvas guides and the mask whose handles to draw (the
 *   mask of the one selected clip that draws, task 0560). It goes out at start-up (also after a webview reload,
 *   when the engine still has the old overlay), on every selection change, on a DPR change, and
 *   on a guide change at most once per animation frame. It also carries the tracking box (task
 *   0766): the armed clip with the box being drawn (at most once per animation frame while
 *   dragging), or the selected tracked object's box; and the numbered boxes of the faces to
 *   choose from while their list is open (task 0775); and the marks and the stroke of the cutout
 *   brush while it is on (task 0930).
 * - `previewLayout` events land in `previewStore.layout`; `getPreviewLayout` fills it once at
 *   start-up unless an event came first.
 */
import {
  type ClipId,
  commands,
  events,
  type PreviewGuide_Deserialize,
  type PreviewMaskTarget,
  type TrackView_Serialize,
} from "@/bindings";
import { instanceOf, MASK_ID } from "@/features/compositing/mask";
import { cutoutTarget, useCutoutStore } from "@/features/cutout/cutoutStore";
import { facesTarget, useFaceChoiceStore } from "@/features/tracking/faceChoice";
import { regionTarget, useTrackingStore } from "@/features/tracking/objectTracking";
import { logError } from "@/ipc/errors";
import { watchDevicePixelRatio } from "@/lib/pixelRatio";
import { BODY_ID } from "@/features/retouch/retouchStore";
import { logTransportError } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { selectionStore } from "@/stores/selectionStore";

import { setPreviewLayout, usePreviewStore } from "./previewStore";

let guides: readonly PreviewGuide_Deserialize[] = [];
let frame: number | null = null;
let sentRatio = 1;
let sentMask: string | null = null;
let sentRegion: string | null = null;
let sentFaces: string | null = null;
let sentCutout: string | null = null;

/**
 * The mask of the one selected clip that draws (its linked audio aside), without one the box of its
 * body reshape, or `null`: the handles show while the clip is the handle clip.
 */
export function maskTarget(
  tracks: readonly TrackView_Serialize[],
  selected: readonly ClipId[],
): PreviewMaskTarget | null {
  const wanted = new Set(selected);
  const visual = tracks.flatMap((track) =>
    track.clips.filter((clip) => wanted.has(clip.id) && clip.visual != null),
  );
  const [only] = visual;
  if (visual.length !== 1 || !only) return null;
  const shown = [MASK_ID, BODY_ID].map((id) => instanceOf(only, id)).find((each) => each?.enabled);
  return shown ? { clip: only.id, instance: shown.id } : null;
}

const currentMask = () =>
  maskTarget(useProjectStore.getState().state?.project.tracks ?? [], selectionStore.getState().clips);

const currentCutout = () => cutoutTarget(useCutoutStore.getState());

/** None while the cutout brush is on: the layout then maps the painted clip, without a yellow box. */
const currentRegion = () =>
  useCutoutStore.getState().brush
    ? null
    : regionTarget(
        useTrackingStore.getState(),
        useProjectStore.getState().state?.project.tracks ?? [],
        selectionStore.getState().clips,
      );

const currentFaces = () => {
  const project = useProjectStore.getState().state?.project;
  return facesTarget(
    useFaceChoiceStore.getState(),
    project?.tracks ?? [],
    project?.trackedRegions ?? [],
    selectionStore.getState().clips,
  );
};

function sendOverlay(): void {
  if (frame !== null) cancelAnimationFrame(frame);
  frame = null;
  sentRatio = window.devicePixelRatio;
  const mask = currentMask();
  sentMask = JSON.stringify(mask);
  const region = currentRegion();
  sentRegion = JSON.stringify(region);
  const faces = currentFaces();
  sentFaces = JSON.stringify(faces);
  const cutout = currentCutout();
  sentCutout = JSON.stringify(cutout);
  commands
    .setPreviewOverlay({
      selected: [...selectionStore.getState().clips],
      guides: [...guides],
      pixelRatio: sentRatio,
      canvasGuides: { ...usePreviewStore.getState().guides },
      mask,
      region,
      faces,
      cutout,
    })
    .catch(logTransportError("setPreviewOverlay"));
}

const sameGuides = (a: readonly PreviewGuide_Deserialize[], b: readonly PreviewGuide_Deserialize[]) =>
  a.length === b.length && a.every((guide, i) => JSON.stringify(guide) === JSON.stringify(b[i]));

const sendNextFrame = () => {
  frame ??= requestAnimationFrame(() => {
    frame = null;
    sendOverlay();
  });
};

/** The guides of the current move (`[]` when it ends); sent at most once per animation frame. */
export function setPreviewGuides(next: readonly PreviewGuide_Deserialize[]): void {
  if (sameGuides(guides, next)) return;
  guides = next;
  sendNextFrame();
}

/** Starts the overlay and layout sync; returns the cleanup. Call once from `App`. */
export function startPreviewSync(): () => void {
  let disposed = false;
  let received = false;
  let stopLayout: (() => void) | null = null;

  void events.previewLayout
    .listen((event) => {
      received = true;
      setPreviewLayout(event.payload);
    })
    .then(async (stop) => {
      if (disposed) {
        stop();
        return;
      }
      stopLayout = stop;
      const layout = await commands.getPreviewLayout();
      if (!received) setPreviewLayout(layout);
    })
    .catch(logError);

  let lastClips = selectionStore.getState().clips;
  const unsubscribe = selectionStore.subscribe((s) => {
    if (s.clips === lastClips) return;
    lastClips = s.clips;
    sendOverlay();
  });
  // A mask added, removed or turned off (the selection stays) and a canvas guide toggled.
  // A tracked region removed (its box goes away) too.
  const stopProject = useProjectStore.subscribe(() => {
    if (
      JSON.stringify(currentMask()) !== sentMask ||
      JSON.stringify(currentRegion()) !== sentRegion ||
      JSON.stringify(currentFaces()) !== sentFaces
    )
      sendOverlay();
  });
  // The draw mode, the box being drawn (once per frame while dragging) and the selected row.
  const stopTracking = useTrackingStore.subscribe(() => {
    if (JSON.stringify(currentRegion()) !== sentRegion) sendNextFrame();
  });
  // The face list opened or closed, a face ticked, the boxes turned on or off.
  const stopFaces = useFaceChoiceStore.subscribe(() => {
    if (JSON.stringify(currentFaces()) !== sentFaces) sendNextFrame();
  });
  // The cutout brush turned on or off, and its stroke (once per frame while painting).
  const stopCutout = useCutoutStore.subscribe(() => {
    if (JSON.stringify(currentCutout()) !== sentCutout) sendNextFrame();
  });
  const stopGuides = usePreviewStore.subscribe((s, before) => {
    if (s.guides !== before.guides) sendOverlay();
  });
  // A DPR change (another monitor, display scaling) also resizes the window on Windows; macOS
  // fires no `resize` for it, so watch the ratio too.
  const onResize = () => {
    if (window.devicePixelRatio !== sentRatio) sendOverlay();
  };
  window.addEventListener("resize", onResize);
  const stopRatio = watchDevicePixelRatio(onResize);
  sendOverlay();

  return () => {
    disposed = true;
    stopLayout?.();
    unsubscribe();
    stopProject();
    stopTracking();
    stopFaces();
    stopCutout();
    stopGuides();
    window.removeEventListener("resize", onResize);
    stopRatio();
    if (frame !== null) cancelAnimationFrame(frame);
    frame = null;
    guides = [];
  };
}
