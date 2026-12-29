/**
 * Pointer input over the preview picture (F1.62, F1.64-F1.66; preview-manipulation.md §2, §10.2).
 * The native preview lets pointer input through to the webview (`HTTRANSPARENT`), so the DOM
 * element under it gets presses, moves, the wheel and the CSS cursor.
 *
 * - While paused, a press on a layer selects its clip (link group; a selected layer under the
 *   pointer wins over the top-most one); a press on no layer clears the selection.
 * - Past `DRAG_THRESHOLD` a press on a layer moves it, on a corner handle scales it about the
 *   pivot, on the rotation handle rotates it: one `setClipProperty` gesture (ADR-0006), `update`
 *   at most once per frame through `beginGesture`, `commit` on release, cancelled by Escape (which
 *   then does nothing else, e.g. full screen stays), window blur and lost capture. Locked layers
 *   can be selected, not dragged. A keyframed position / scale / rotation starts from the values
 *   `evaluateClip` gives at the playhead (requested on the press; until they arrive the press
 *   waits) and is sent with the playhead as `at`, so the drag writes the keyframe there.
 * - Ctrl+wheel (also ⌘+wheel on macOS) zooms (not during a manipulation); while zoomed, a left
 *   drag that hits no layer and any middle drag pan.
 * - A press while playing only pauses: the layout is not published during playback.
 * - A double-click on a title opens the docked text editor below the preview (F2.02).
 * - "Track object" (task 0766) arms a draw mode: a drag past `DRAG_THRESHOLD` draws a box on the
 *   armed clip's source picture (the draft the engine draws), and the release starts tracking when
 *   the box is big enough; otherwise the mode stays armed. No selection change, no move gesture;
 *   Escape leaves the mode.
 * - The cutout brush (task 0930) paints on the armed clip in the same way: every press and drag is one
 *   stroke, drawn by the engine, and the release adds it. The brush stays on for the next stroke.
 *
 * The values come from the pure functions of `manipulate.ts`; stores and IPC come in as `deps`.
 */
import {
  type ClipId,
  commands,
  type EditPhase,
  type EffectInstanceRef,
  type ParamValue,
  type PreviewGuide_Deserialize,
  type PropertyValue,
  type RegionBox,
  type TrackedRegionId,
  type Time,
  type VisualValues,
} from "@/bindings";
import {
  hitMaskHandle,
  type MaskHandle,
  maskRotation,
  maskSizeAt,
  movedMaskCenter,
  rotatedMask,
  type ScreenMask,
  uvAt,
} from "@/features/compositing/mask";
import { pickKeyColor } from "@/features/compositing/compositingActions";
import { canvasPointAt, disarmEyedropper, eyedropperStore } from "@/features/compositing/eyedropper";
import { paintCutout } from "@/features/cutout/cutoutActions";
import { brushTarget, disarmBrush, setBrushStroke } from "@/features/cutout/cutoutStore";
import { extendStroke } from "@/features/cutout/strokePoints";
import { animKeyOf, editAt, isAnimated } from "@/features/keyframes/keyframes";
import { editTextClip } from "@/features/text/addText";
import { DRAG_THRESHOLD } from "@/features/timeline/hitTest";
import {
  disarmTracking,
  drawingTarget,
  setTrackingDraft,
  startTracking,
} from "@/features/tracking/objectTracking";
import { hitFace, toggleFace } from "@/features/tracking/faceChoice";
import { boxFromDrag, isBigEnough, type ScreenRegion } from "@/features/tracking/regionDraw";
import { withCompanions } from "@/features/timeline/selection";
import { beginGesture, type Gesture } from "@/ipc/gesture";
import { isZoomWheel } from "@/lib/platform";
import { playheadStore } from "@/stores/playheadStore";
import { type ProjectState, useProjectStore } from "@/stores/projectStore";
import { clearSelection, selectionStore, setSelection } from "@/stores/selectionStore";

import {
  angleAround,
  boundsOf,
  cornerCursor,
  freeScale,
  HANDLE_RADIUS,
  hitHandle,
  hitLayer,
  insideQuad,
  lockAxis,
  movedPosition,
  type Point,
  rotatedValue,
  type ScreenLayer,
  type ScreenLayout,
  SNAP_DISTANCE,
  snapMove,
  snapTargets,
  toWindow,
  uniformScale,
  unwrapAngle,
} from "./manipulate";
import { setPreviewGuides } from "./overlaySync";
import { dragPreviewPan, usePreviewStore, zoomPreview } from "./previewStore";
import { type Pan } from "./previewView";
import { pausePlayback } from "./transport";

/** The values a drag starts from: what is drawn at the playhead. */
export type StartValues = { position: Point; scale: Point; rotation: number };

/** `values` while the evaluated values of an animated clip are still on their way. */
export const PENDING = "pending";

export type PreviewPointerDeps = {
  layout: () => ScreenLayout;
  dpr: () => number;
  playing: () => boolean;
  pause: () => void;
  zoomed: () => boolean;
  /** One zoom step around `offset` (physical pixels from the area's centre). */
  zoom: (direction: -1 | 1, offset: Point) => void;
  pan: () => Pan;
  dragPan: (start: Pan, dx: number, dy: number) => void;
  selection: () => readonly ClipId[];
  /** Selects `clip` with its link group. */
  select: (clip: ClipId) => void;
  clear: () => void;
  /**
   * A press landed on `clip`'s layer: a drag may follow, so its start values can be fetched now
   * (`evaluateClip` for a keyframed transform).
   */
  prepare?: (clip: ClipId) => void;
  /**
   * The clip's position, scale and rotation at the playhead, `null` when it has no visual
   * properties, or `PENDING` while they are being evaluated (the drag starts on a later move).
   */
  values: (clip: ClipId) => StartValues | null | typeof PENDING;
  canvasSize: () => { width: number; height: number } | null;
  setGuides: (guides: readonly PreviewGuide_Deserialize[]) => void;
  send: (clip: ClipId, value: PropertyValue, phase: EditPhase) => Promise<unknown>;
  /** One mask parameter (task 0560), at the playhead. */
  sendEffect: (
    ref: EffectInstanceRef,
    param: string,
    value: ParamValue,
    phase: EditPhase,
  ) => Promise<unknown>;
  /** The clips the armed chroma key picker sets the key of, or `null` (task 0560). */
  eyedropper?: () => readonly ClipId[] | null;
  /** A pick at canvas pixel `point` on `clip`'s picture, for the key of `clips`; disarms. */
  pick?: (clips: readonly ClipId[], clip: ClipId, point: Point) => void;
  disarm?: () => void;
  /** A double-click on `clip`'s layer: opens the text editor when it is a title. */
  editText?: (clip: ClipId) => void;
  /**
   * The armed "Track object" draw mode (task 0766): the clip the box is drawn on and its source
   * aspect (width / height, for Shift = square), or `null`.
   */
  regionDraw?: () => { clip: ClipId; aspect: number } | null;
  /** The box being drawn, or `null` when there is none (any more). */
  setDraft?: (box: RegionBox | null) => void;
  /** A box big enough was released: tracking starts (and the mode ends). */
  track?: (clip: ClipId, box: RegionBox) => void;
  disarmRegion?: () => void;
  /** The armed cutout brush (task 0930): the clip and the time of the painted frame, or `null`. */
  brush?: () => { clip: ClipId; at: Time } | null;
  /** The stroke being painted (source UV), empty when there is none (any more). */
  setStroke?: (stroke: readonly Point[]) => void;
  /** A stroke on the frame at `at` was released. */
  paint?: (clip: ClipId, at: Time, stroke: readonly Point[]) => void;
  disarmBrush?: () => void;
  /** A click on a found face's box ticks or unticks it (task 0775). */
  toggleFace?: (region: TrackedRegionId) => void;
};

type Clip = ProjectState["project"]["tracks"][number]["clips"][number];

function findClip(id: ClipId): Clip | null {
  for (const track of useProjectStore.getState().state?.project.tracks ?? [])
    for (const clip of track.clips) if (clip.id === id) return clip;
  return null;
}

/** The transform properties a preview drag edits. */
const TRANSFORM_KEYS = ["position", "scale", "rotation"] as const;

type Evaluation = {
  clip: ClipId;
  at: Time;
  revision: number;
  /** `undefined` while in flight, `null` when it failed or the clip has no visual values. */
  visual: VisualValues | null | undefined;
};

/** The last `evaluateClip` of a pressed clip with a keyframed transform (one press at a time). */
let evaluation: Evaluation | null = null;

/** The evaluation of `clip` at the playhead and the current revision, started when missing. */
function evaluated(clip: ClipId): Evaluation {
  const at = playheadStore.getState().time;
  const revision = useProjectStore.getState().state?.revision ?? 0;
  const e = evaluation;
  if (e && e.clip === clip && e.at === at && e.revision === revision) return e;
  const next: Evaluation = { clip, at, revision, visual: undefined };
  evaluation = next;
  commands.evaluateClip(clip, at).then(
    (values) => (next.visual = values.visual ?? null),
    () => (next.visual = null),
  );
  return next;
}

const isTransformAnimated = (clip: Clip) => TRANSFORM_KEYS.some((key) => isAnimated(clip, key));

/**
 * The start values of a drag: static properties as the model holds them, keyframed ones as
 * `evaluateClip` gives them at the playhead (never the static value, which is not drawn).
 */
function clipValues(id: ClipId): StartValues | null | typeof PENDING {
  const clip = findClip(id);
  const visual = clip?.visual;
  if (!clip || !visual) return null;
  let live: VisualValues | null = null;
  if (isTransformAnimated(clip)) {
    const e = evaluated(id);
    if (e.visual === undefined) return PENDING;
    if (e.visual === null) return null;
    live = e.visual;
  }
  const position = live && isAnimated(clip, "position") ? live.position : visual.position.value;
  const scale = live && isAnimated(clip, "scale") ? live.scale : visual.scale.value;
  const rotation = live && isAnimated(clip, "rotation") ? live.rotation : visual.rotation.value;
  return {
    position: { x: position.x ?? 0, y: position.y ?? 0 },
    scale: { x: scale.x ?? 1, y: scale.y ?? 1 },
    rotation: rotation ?? 0,
  };
}

/** Starts evaluating a pressed clip's keyframed transform, so a drag can start from it. */
function prepareClip(id: ClipId) {
  const clip = findClip(id);
  if (clip && isTransformAnimated(clip)) evaluated(id);
}

/**
 * One drag update or commit, as the inspector sends it: a keyframed property writes (or adds) the
 * keyframe at the playhead, a static one the static value (`at: null`).
 */
function sendClipProperty(id: ClipId, value: PropertyValue, phase: EditPhase) {
  const key = animKeyOf(value.property);
  const clip = findClip(id);
  const at = key && clip ? editAt([clip], key, playheadStore.getState().time) : null;
  return commands.setClipProperty([id], value, at, phase);
}

/** The stores and commands of the app. */
export const appPointerDeps: PreviewPointerDeps = {
  layout: () => usePreviewStore.getState().layout,
  dpr: () => window.devicePixelRatio,
  playing: () => {
    const s = playheadStore.getState();
    return (s.source?.state ?? s.state) === "playing";
  },
  pause: pausePlayback,
  zoomed: () => usePreviewStore.getState().zoom.kind === "percent",
  zoom: zoomPreview,
  pan: () => usePreviewStore.getState().pan,
  dragPan: dragPreviewPan,
  selection: () => selectionStore.getState().clips,
  select: (clip) =>
    setSelection(withCompanions(useProjectStore.getState().state?.project.tracks ?? [], [clip])),
  clear: clearSelection,
  prepare: prepareClip,
  values: clipValues,
  canvasSize: () => {
    const settings = useProjectStore.getState().state?.project.settings;
    return settings ? { width: settings.width, height: settings.height } : null;
  },
  setGuides: setPreviewGuides,
  send: sendClipProperty,
  sendEffect: (ref, param, value, phase) =>
    commands.setEffectParam([ref], param, value, playheadStore.getState().time, phase),
  eyedropper: () => eyedropperStore.getState().clips,
  pick: (clips, clip, point) => void pickKeyColor(clips, clip, point),
  disarm: disarmEyedropper,
  editText: (clip) => void editTextClip(useProjectStore.getState().state?.project.tracks ?? [], clip),
  regionDraw: drawingTarget,
  setDraft: setTrackingDraft,
  track: (clip, box) => void startTracking(clip, box),
  disarmRegion: disarmTracking,
  brush: brushTarget,
  setStroke: setBrushStroke,
  paint: (clip, at, stroke) => void paintCutout(clip, at, stroke),
  disarmBrush,
  toggleFace,
};

/** The pointer travel (CSS px) after which a stroke gets its next point. */
const STROKE_STEP = 2;

/** Ctrl+wheel travel (CSS px of `deltaY`) per zoom step; one mouse notch is about 100. */
const WHEEL_STEP = 50;

/** A clockwise arrow for the rotation handle, with `grab` where SVG cursors are not supported. */
const ROTATE_CURSOR = `url("data:image/svg+xml,${encodeURIComponent(
  '<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" ' +
    'stroke-linecap="round" stroke-linejoin="round"><g stroke="black" stroke-width="4">' +
    '<path d="M20 12a8 8 0 1 1-2.34-5.66"/><path d="M20 4v5h-5"/></g><g stroke="white" stroke-width="2">' +
    '<path d="M20 12a8 8 0 1 1-2.34-5.66"/><path d="M20 4v5h-5"/></g></svg>',
)}") 12 12, grab`;

type Target =
  | { kind: "move"; layer: ScreenLayer }
  | { kind: "corner"; layer: ScreenLayer; index: 0 | 1 | 2 | 3 }
  | { kind: "rotate"; layer: ScreenLayer }
  | { kind: "mask"; layer: ScreenLayer; mask: ScreenMask; handle: MaskHandle };

/** What a drag sends: a clip property, or one parameter of the edited mask. */
type DragValue = PropertyValue | { param: string; value: ParamValue };

type Drag = {
  pointerId: number;
  gesture: Gesture<DragValue>;
  valueAt: (event: PointerEvent) => DragValue | null;
  /** The last value sent, as JSON: an unchanged value is not sent again. */
  last: string | null;
  move: boolean;
};

type State =
  | { mode: "idle" }
  /** A press on a layer or handle, before the drag threshold. */
  | {
      mode: "pressed";
      pointerId: number;
      client: Point;
      p0: Point;
      layout: ScreenLayout;
      target: Target;
    }
  | { mode: "drag"; drag: Drag }
  | { mode: "pan"; pointerId: number; client: Point; pan: Pan }
  /** A press in the armed draw mode; `dragging` once past the threshold (the draft shows). */
  | {
      mode: "region";
      pointerId: number;
      client: Point;
      p0: Point;
      region: ScreenRegion;
      clip: ClipId;
      aspect: number;
      dragging: boolean;
    }
  /** A stroke of the cutout brush; `last` is the client point of its newest point. */
  | {
      mode: "brush";
      pointerId: number;
      last: Point;
      region: ScreenRegion;
      clip: ClipId;
      at: Time;
      stroke: readonly Point[];
    }
  /** A drag Escape or blur cancelled: ignore the pointer until it is released. */
  | { mode: "done"; pointerId: number };

export function attachPreviewPointer(
  element: HTMLElement,
  deps: PreviewPointerDeps = appPointerDeps,
): () => void {
  let state: State = { mode: "idle" };
  let wheel = 0;

  const here = (event: { clientX: number; clientY: number }) =>
    toWindow(event, element.getBoundingClientRect(), deps.dpr());
  const setCursor = (cursor: string) => {
    if (element.style.cursor !== cursor) element.style.cursor = cursor;
  };
  const idleCursor = () => (deps.zoomed() ? "grab" : "");

  const targetAt = (layout: ScreenLayout, p: Point): Target | null => {
    const mask = layout.mask;
    const maskLayer = mask && layout.layers.find((l) => l.clip === mask.clip);
    if (mask && maskLayer && !maskLayer.locked) {
      const handle = hitMaskHandle(mask, p, HANDLE_RADIUS * deps.dpr());
      if (handle) return { kind: "mask", layer: maskLayer, mask, handle };
    }
    const handle = hitHandle(layout, p, deps.dpr());
    if (handle) return handle;
    const layer = hitLayer(layout, p, deps.selection());
    return layer ? { kind: "move", layer } : null;
  };

  /** The found face under `p`; the clip's own handles come first. */
  const faceAt = (layout: ScreenLayout, p: Point, target: Target | null): TrackedRegionId | null =>
    deps.toggleFace && (!target || target.kind === "move")
      ? hitFace(layout.faces ?? [], (corners) => insideQuad(corners, p))
      : null;

  const cursorFor = (target: Target): string => {
    if (target.kind === "corner") return cornerCursor(target.layer, target.index);
    if (target.kind === "rotate") return ROTATE_CURSOR;
    if (target.kind === "mask")
      return target.handle === "rotate" ? ROTATE_CURSOR : target.handle === "center" ? "move" : "ew-resize";
    return target.layer.locked ? "" : "move";
  };

  const hover = (event: PointerEvent) => {
    if (deps.eyedropper?.() || deps.regionDraw?.() || deps.brush?.()) {
      setCursor("crosshair");
      return;
    }
    if (deps.playing()) {
      setCursor(idleCursor());
      return;
    }
    const layout = deps.layout();
    const p = here(event);
    const target = targetAt(layout, p);
    if (faceAt(layout, p, target)) {
      setCursor("pointer");
      return;
    }
    setCursor(target ? cursorFor(target) || idleCursor() : idleCursor());
  };

  /** Ends a drag (a move's guides go away) and returns to `next`. */
  const endDrag = (drag: Drag, next: State) => {
    if (drag.move) deps.setGuides([]);
    state = next;
  };

  const reset = () => {
    state = { mode: "idle" };
    setCursor(idleCursor());
  };

  /** A move: start + travel / canvas size, Shift on one axis, snapped unless Alt is held. */
  const moveValue = (layout: ScreenLayout, layer: ScreenLayer, p0: Point, start: StartValues) => {
    const box = boundsOf(layer.corners);
    const targets = snapTargets(layout, layer.clip);
    return (event: PointerEvent): PropertyValue => {
      const p = here(event);
      const raw = { x: p.x - p0.x, y: p.y - p0.y };
      const horizontal = Math.abs(raw.x) >= Math.abs(raw.y);
      const delta = event.shiftKey ? lockAxis(raw) : raw;
      const free = event.shiftKey ? { x: horizontal, y: !horizontal } : { x: true, y: true };
      const canvas = deps.canvasSize();
      let moved = delta;
      let guides: PreviewGuide_Deserialize[] = [];
      if (!event.altKey && canvas) {
        const distance = SNAP_DISTANCE * deps.dpr();
        ({ delta: moved, guides } = snapMove(box, delta, targets, distance, free, layout.canvasRect, canvas));
      }
      deps.setGuides(guides);
      return { property: "position", value: movedPosition(start.position, moved, layout.canvasRect) };
    };
  };

  /** A corner: uniform by distance from the pivot, Shift free along the layer's axes. */
  const scaleValue =
    (layer: ScreenLayer, p0: Point, start: StartValues) =>
    (event: PointerEvent): PropertyValue => {
      const p = here(event);
      const value = event.shiftKey
        ? freeScale(start.scale, layer, p0, p)
        : uniformScale(start.scale, layer.pivot, p0, p);
      return { property: "scale", value };
    };

  /** The rotation handle: the unwrapped angle around the pivot, Shift in 15° steps. */
  const rotateValue = (layer: ScreenLayer, p0: Point, start: StartValues) => {
    const a0 = angleAround(layer.pivot, p0);
    let turned = 0;
    return (event: PointerEvent): PropertyValue => {
      turned = unwrapAngle(turned, angleAround(layer.pivot, here(event)) - a0);
      return { property: "rotation", value: rotatedValue(start.rotation, turned, event.shiftKey) };
    };
  };

  /** A mask handle: the centre moves, the width / height handles size, the top handle rotates. */
  const maskValue = (mask: ScreenMask, handle: MaskHandle, p0: Point) => {
    const rotation = maskRotation(mask);
    return (event: PointerEvent): DragValue | null => {
      const p = here(event);
      switch (handle) {
        case "center": {
          const center = movedMaskCenter(mask, p0, p);
          return center && { param: "center", value: center };
        }
        case "width":
        case "height": {
          const size = maskSizeAt(mask, handle, p);
          return size === null ? null : { param: handle, value: size };
        }
        case "rotate": {
          const angle = rotatedMask(mask, rotation, p0, p, event.shiftKey);
          return angle === null ? null : { param: "rotation", value: angle };
        }
      }
    };
  };

  const startMaskDrag = (
    s: Extract<State, { mode: "pressed" }>,
    target: Extract<Target, { kind: "mask" }>,
  ) => {
    const ref = { clip: target.mask.clip, effect: target.mask.instance };
    const drag: Drag = {
      pointerId: s.pointerId,
      gesture: beginGesture<DragValue>((value, phase) =>
        "param" in value ? deps.sendEffect(ref, value.param, value.value, phase) : Promise.resolve(),
      ),
      valueAt: maskValue(target.mask, target.handle, s.p0),
      last: null,
      move: false,
    };
    setCursor(cursorFor(target));
    return { mode: "drag" as const, drag };
  };

  const startDrag = (s: Extract<State, { mode: "pressed" }>): State => {
    const { target, p0, layout } = s;
    if (target.kind === "mask") return startMaskDrag(s, target);
    const { layer } = target;
    const start = deps.values(layer.clip);
    // Still evaluating: stay pressed, the next move tries again.
    if (start === PENDING) return s;
    if (!start) return { mode: "done", pointerId: s.pointerId };
    const valueAt =
      target.kind === "move"
        ? moveValue(layout, layer, p0, start)
        : target.kind === "corner"
          ? scaleValue(layer, p0, start)
          : rotateValue(layer, p0, start);
    const clip = layer.clip;
    const drag: Drag = {
      pointerId: s.pointerId,
      gesture: beginGesture<DragValue>((value, phase) =>
        "property" in value ? deps.send(clip, value, phase) : Promise.resolve(),
      ),
      valueAt,
      last: null,
      move: target.kind === "move",
    };
    setCursor(cursorFor(target));
    return { mode: "drag", drag };
  };

  const updateDrag = (drag: Drag, event: PointerEvent) => {
    const value = drag.valueAt(event);
    if (value === null) return;
    const key = JSON.stringify(value);
    if (key === drag.last) return;
    drag.last = key;
    drag.gesture.update(value);
  };

  /** Escape, blur, lost capture: the gesture is cancelled and the clip returns. */
  const cancelDrag = (next: State) => {
    if (state.mode !== "drag") return;
    const { drag } = state;
    void drag.gesture.cancel();
    endDrag(drag, next);
    setCursor(next.mode === "idle" ? idleCursor() : "");
  };

  const onPointerDown = (event: PointerEvent) => {
    if (state.mode !== "idle") return;
    if (event.button === 1) {
      // The middle button would start the WebView's auto-scroll.
      event.preventDefault();
      if (!deps.zoomed()) return;
      startPan(event);
      return;
    }
    if (event.button !== 0) return;
    if (deps.playing()) {
      deps.pause();
      return;
    }
    const layout = deps.layout();
    const p0 = here(event);
    const armed = deps.eyedropper?.();
    if (armed) {
      event.preventDefault();
      const canvas = deps.canvasSize();
      const point = canvas && canvasPointAt(p0, layout.canvasRect, canvas);
      const layer = layout.layers.find((l) => armed.includes(l.clip));
      deps.disarm?.();
      setCursor(idleCursor());
      if (point && layer) deps.pick?.(armed, layer.clip, point);
      return;
    }
    const drawing = deps.regionDraw?.();
    if (drawing) {
      event.preventDefault();
      const region = layout.region;
      // The engine has not published the clip's mapping (yet), or the clip is not on screen.
      if (!region || region.clip !== drawing.clip) return;
      capture(event);
      state = {
        mode: "region",
        pointerId: event.pointerId,
        client: { x: event.clientX, y: event.clientY },
        p0,
        region,
        clip: drawing.clip,
        aspect: drawing.aspect,
        dragging: false,
      };
      return;
    }
    const brush = deps.brush?.();
    if (brush) {
      event.preventDefault();
      const region = layout.region;
      const point = region?.clip === brush.clip ? uvAt(region, p0) : null;
      if (!region || !point) return;
      capture(event);
      const last = { x: event.clientX, y: event.clientY };
      state = { mode: "brush", pointerId: event.pointerId, last, region, ...brush, stroke: [point] };
      deps.setStroke?.(state.stroke);
      return;
    }
    const target = targetAt(layout, p0);
    const face = faceAt(layout, p0, target);
    if (face) {
      event.preventDefault();
      deps.toggleFace?.(face);
      return;
    }
    if (!target) {
      deps.clear();
      if (deps.zoomed()) startPan(event);
      return;
    }
    if (!deps.selection().includes(target.layer.clip)) deps.select(target.layer.clip);
    if (target.kind !== "mask" && !target.layer.locked) deps.prepare?.(target.layer.clip);
    capture(event);
    state = {
      mode: "pressed",
      pointerId: event.pointerId,
      client: { x: event.clientX, y: event.clientY },
      p0,
      layout,
      target,
    };
  };

  /** DOM capture for trusted input only: for `nativeInput.ts` events the shell captures natively. */
  const capture = (event: PointerEvent) => {
    if (event.isTrusted) element.setPointerCapture(event.pointerId);
  };

  const startPan = (event: PointerEvent) => {
    capture(event);
    state = {
      mode: "pan",
      pointerId: event.pointerId,
      client: { x: event.clientX, y: event.clientY },
      pan: deps.pan(),
    };
    setCursor("grabbing");
  };

  const onPointerMove = (event: PointerEvent) => {
    const s = state;
    switch (s.mode) {
      case "idle":
        hover(event);
        return;
      case "pressed": {
        if (event.pointerId !== s.pointerId) return;
        const travel = Math.hypot(event.clientX - s.client.x, event.clientY - s.client.y);
        if (travel <= DRAG_THRESHOLD) return;
        if (s.target.layer.locked) {
          setCursor("not-allowed");
          return;
        }
        state = startDrag(s);
        if (state.mode !== "pressed") onPointerMove(event);
        return;
      }
      case "drag":
        if (event.pointerId !== s.drag.pointerId) return;
        if (!s.drag.gesture.active) {
          endDrag(s.drag, { mode: "done", pointerId: s.drag.pointerId });
          setCursor("");
          return;
        }
        updateDrag(s.drag, event);
        return;
      case "region": {
        if (event.pointerId !== s.pointerId) return;
        if (!s.dragging) {
          const travel = Math.hypot(event.clientX - s.client.x, event.clientY - s.client.y);
          if (travel <= DRAG_THRESHOLD) return;
          state = { ...s, dragging: true };
        }
        deps.setDraft?.(boxFromDrag(s.region, s.p0, here(event), event.shiftKey, s.aspect));
        return;
      }
      case "brush": {
        if (event.pointerId !== s.pointerId) return;
        // Put away meanwhile (another clip selected, playback, undo): the stroke does not count.
        if (deps.brush?.()?.clip !== s.clip) {
          state = { mode: "done", pointerId: s.pointerId };
          return;
        }
        if (Math.hypot(event.clientX - s.last.x, event.clientY - s.last.y) < STROKE_STEP) return;
        const point = uvAt(s.region, here(event));
        if (!point) return;
        const stroke = extendStroke(s.stroke, point);
        state = { ...s, last: { x: event.clientX, y: event.clientY }, stroke };
        deps.setStroke?.(stroke);
        return;
      }
      case "pan": {
        if (event.pointerId !== s.pointerId) return;
        const dpr = deps.dpr();
        deps.dragPan(s.pan, (event.clientX - s.client.x) * dpr, (event.clientY - s.client.y) * dpr);
        return;
      }
      default:
        return;
    }
  };

  const ownPointer = (event: PointerEvent) => {
    const s = state;
    if (s.mode === "idle") return false;
    return event.pointerId === (s.mode === "drag" ? s.drag.pointerId : s.pointerId);
  };

  const onPointerUp = (event: PointerEvent) => {
    if (!ownPointer(event)) return;
    const s = state;
    if (s.mode === "drag") {
      const { drag } = s;
      const value = drag.valueAt(event);
      if (drag.gesture.active) {
        if (value !== null) void drag.gesture.commit(value);
        else void drag.gesture.cancel();
      }
      endDrag(drag, { mode: "idle" });
    }
    if (s.mode === "region" && s.dragging) {
      const box = boxFromDrag(s.region, s.p0, here(event), event.shiftKey, s.aspect);
      // Too small: the box goes away and the mode stays armed for another try.
      if (box && isBigEnough(box)) deps.track?.(s.clip, box);
      else deps.setDraft?.(null);
    }
    if (s.mode === "brush") {
      if (deps.brush?.()?.clip === s.clip) deps.paint?.(s.clip, s.at, s.stroke);
      deps.setStroke?.([]);
    }
    reset();
    // Untrusted events come from `nativeInput.ts`; the shell holds the native capture for them.
    if (event.isTrusted && element.hasPointerCapture(event.pointerId)) {
      element.releasePointerCapture(event.pointerId);
    }
  };

  const onLost = (event: PointerEvent) => {
    if (!ownPointer(event)) return;
    if (state.mode === "region") deps.setDraft?.(null);
    if (state.mode === "brush") deps.setStroke?.([]);
    cancelDrag({ mode: "idle" });
    reset();
  };

  // Capture phase: before the gesture's own Escape handler and the shortcut registry, so the
  // drag ends here and Escape does nothing else (full screen stays).
  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === "Escape" && state.mode === "idle" && deps.eyedropper?.()) {
      event.preventDefault();
      deps.disarm?.();
      setCursor(idleCursor());
      return;
    }
    if (
      event.key === "Escape" &&
      (state.mode === "region" || (state.mode === "idle" && deps.regionDraw?.()))
    ) {
      event.preventDefault();
      deps.disarmRegion?.();
      // A drawing press is ignored until it is released.
      state = state.mode === "region" ? { mode: "done", pointerId: state.pointerId } : state;
      setCursor(idleCursor());
      return;
    }
    if (event.key === "Escape" && (state.mode === "brush" || (state.mode === "idle" && deps.brush?.()))) {
      event.preventDefault();
      deps.disarmBrush?.();
      state = state.mode === "brush" ? { mode: "done", pointerId: state.pointerId } : state;
      setCursor(idleCursor());
      return;
    }
    if (event.key !== "Escape" || state.mode !== "drag") return;
    event.preventDefault();
    cancelDrag({ mode: "done", pointerId: state.drag.pointerId });
  };
  const onBlur = () => {
    if (state.mode === "drag") cancelDrag({ mode: "done", pointerId: state.drag.pointerId });
    if (state.mode === "region") {
      deps.setDraft?.(null);
      state = { mode: "done", pointerId: state.pointerId };
    }
    if (state.mode === "brush") {
      deps.setStroke?.([]);
      state = { mode: "done", pointerId: state.pointerId };
    }
  };

  const onDoubleClick = (event: MouseEvent) => {
    if (event.button !== 0 || deps.playing() || !deps.editText || deps.regionDraw?.() || deps.brush?.())
      return;
    if (faceAt(deps.layout(), here(event), null)) return;
    const layer = hitLayer(deps.layout(), here(event), deps.selection());
    if (layer) deps.editText(layer.clip);
  };

  const onWheel = (event: WheelEvent) => {
    if (!isZoomWheel(event)) return;
    // No page zoom, ever.
    event.preventDefault();
    if (state.mode === "drag" || state.mode === "pressed") return;
    if (state.mode === "region" || state.mode === "brush") return;
    wheel += event.deltaY;
    if (Math.abs(wheel) < WHEEL_STEP) return;
    const direction = wheel < 0 ? 1 : -1;
    wheel = 0;
    const box = element.getBoundingClientRect();
    const dpr = deps.dpr();
    deps.zoom(direction, {
      x: (event.clientX - box.left - box.width / 2) * dpr,
      y: (event.clientY - box.top - box.height / 2) * dpr,
    });
  };

  setCursor(idleCursor());
  // The cursor follows zoom changes (`grab` while zoomed) when nothing is pressed.
  const unsubscribe = usePreviewStore.subscribe((s, before) => {
    if (s.zoom !== before.zoom && state.mode === "idle") setCursor(idleCursor());
  });

  element.addEventListener("wheel", onWheel, { passive: false });
  element.addEventListener("dblclick", onDoubleClick);
  element.addEventListener("pointerdown", onPointerDown);
  element.addEventListener("pointermove", onPointerMove);
  element.addEventListener("pointerup", onPointerUp);
  element.addEventListener("pointercancel", onLost);
  element.addEventListener("lostpointercapture", onLost);
  window.addEventListener("keydown", onKeyDown, true);
  window.addEventListener("blur", onBlur);
  return () => {
    cancelDrag({ mode: "idle" });
    state = { mode: "idle" };
    unsubscribe();
    element.removeEventListener("wheel", onWheel);
    element.removeEventListener("dblclick", onDoubleClick);
    element.removeEventListener("pointerdown", onPointerDown);
    element.removeEventListener("pointermove", onPointerMove);
    element.removeEventListener("pointerup", onPointerUp);
    element.removeEventListener("pointercancel", onLost);
    element.removeEventListener("lostpointercapture", onLost);
    window.removeEventListener("keydown", onKeyDown, true);
    window.removeEventListener("blur", onBlur);
  };
}
