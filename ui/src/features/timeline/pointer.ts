/**
 * Pointer interaction on the timeline canvas (timeline design §12.2): seek on the ruler (exact on
 * press, scrub while dragging, exact on release; playback.md §8), select
 * clips, a gap (§4.6) or a marquee on the lanes, move and trim clips as ADR-0006 gestures, and select and
 * drag the keyframe diamonds of the selected clips (F2.58, `moveKeyframes`), and select cuts and
 * drag the edges of their transitions (task 0550, `setTransitionDuration`), and drag the volume
 * line of clips with sound up and down (`setClipProperty` volume). The values come from the pure
 * functions in `editDrag.ts`, `keyframeMarks.ts`, `transitions.ts` and `volumeLine.ts`; this
 * module only wires pointer events, stores and IPC.
 *
 * A press becomes a drag only past `DRAG_THRESHOLD`, so a click never sends a gesture. Once a
 * drag starts, `update` goes out at most once per frame (through `beginGesture`) and `commit` on
 * pointer-up; Escape, blur and lost capture cancel (gesture.ts and `lostpointercapture` here).
 */
import { type ClipId, commands, type EditPhase, type Time } from "@/bindings";
import { beginGesture, type Gesture } from "@/ipc/gesture";
import { frameDuration } from "@/lib/time";
import { playheadStore, seekTo } from "@/stores/playheadStore";
import type { KeyMark } from "@/features/keyframes/keyframes";
import {
  clearKeyframeSelection,
  keyframeSelectionStore,
  setKeyframeSelection,
} from "@/stores/keyframeSelectionStore";
import { useProjectStore } from "@/stores/projectStore";
import {
  clearSelection,
  selectionStore,
  setCutSelection,
  setGapSelection,
  setSelection,
} from "@/stores/selectionStore";
import { useUiStore } from "@/stores/uiStore";

import { type DragContext, moveValue, type MoveValue, planMove, planTrim, trimValue } from "./editDrag";
import { gapOnTrack } from "./gap";
import { xToTime, timeToX, type Viewport } from "./geometry";
import { clipsInRect, type Hit, hitTest, pastThreshold, type Rect } from "./hitTest";
import {
  keyDragOffset,
  keyframeHit,
  type MarkHit,
  movedMarks,
  planKeyDrag,
  pressMarks,
} from "./keyframeMarks";
import { type ClickModifiers, clickSelection, pressSelection, withLinked } from "./selection";
import { toFrameGrid } from "./snapping";
import { cutAtEdge, edgeDragDuration, transitionHit, type TransitionHit } from "./transitions";
import { volumeDragGain, type VolumeHit, volumeLineHit } from "./volumeLine";

/** What the canvas draws on top of the model while the pointer is busy. */
export type PointerOverlay = {
  marquee: Rect | null;
  snapLine: number | null;
  /** The volume line drag: the pointer (canvas CSS px) and the gain it sends. */
  volume: { x: number; y: number; gain: number } | null;
};

export type PointerDeps = {
  viewport: () => Viewport;
  overlay: PointerOverlay;
  requestDraw: () => void;
};

type Drag<V> = {
  gesture: Gesture<V>;
  valueAt: (event: PointerEvent) => V;
  /** The last value Rust accepted, committed instead when the final one was rejected. */
  lastValid: V | null;
  blocked: boolean;
};

type Press = { x0: number; y0: number; mods: ClickModifiers; before: readonly ClipId[] };

type State =
  | { mode: "idle" }
  /** Dragging the playhead on the ruler: the engine follows with scrub seeks (playback.md §8). */
  | { mode: "seek"; last: Time; moved: boolean }
  /** A press on a clip; `volume` when it is on the clip's draggable volume line. */
  | ({
      mode: "clip";
      hit: Extract<Hit, { kind: "clip" }>;
      locked: boolean;
      volume: VolumeHit | null;
    } & Press)
  | ({ mode: "lane"; marquee: boolean; track: number | null } & Press)
  | { mode: "move"; drag: Drag<MoveValue> }
  | { mode: "trim"; drag: Drag<number> }
  /** Dragging a clip's volume line: the gain, as one `setClipProperty` gesture. */
  | { mode: "volume"; drag: Drag<number> }
  /** A press on a transition block: a click selects its cut, a drag on an edge changes its length. */
  | ({ mode: "transition"; hit: TransitionHit; locked: boolean } & Press)
  | { mode: "transitionDrag"; drag: Drag<number> }
  /** A press on a keyframe diamond: a click selects it and seeks there, a drag retimes. */
  | ({ mode: "key"; mark: MarkHit } & Press)
  /** Dragging diamonds; `base` is the diamond selection to restore if the drag is cancelled. */
  | { mode: "keyDrag"; drag: Drag<number>; base: readonly KeyMark[]; end: () => void }
  /** A gesture that Escape or blur cancelled: ignore the pointer until it is released. */
  | { mode: "done" };

const sameValue = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

export function attachPointerInteraction(canvas: HTMLCanvasElement, deps: PointerDeps): () => void {
  let state: State = { mode: "idle" };

  const local = (event: PointerEvent) => {
    const rect = canvas.getBoundingClientRect();
    return { x: event.clientX - rect.left, y: event.clientY - rect.top };
  };
  const project = () => useProjectStore.getState().state?.project;
  const tracks = () => project()?.tracks ?? [];
  const trackHeight = () => useUiStore.getState().trackHeight;
  /** A ruler press on a marker's flag jumps to it exactly (F2.88); elsewhere it seeks to `x`. */
  const markerTimeAt = (x: number): number | null => {
    for (const marker of project()?.markers ?? []) {
      const left = timeToX(marker.time, deps.viewport());
      if (x >= left && x <= left + 8) return marker.time;
    }
    return null;
  };
  /** The time under `x` on the ruler, on the project frame grid so cuts at the playhead land on frames. */
  const rulerTime = (x: number): Time => {
    const time = xToTime(x, deps.viewport());
    const p = project();
    return p ? toFrameGrid(time, frameDuration(p.settings.frameRate)) : time;
  };
  const modifiers = (event: PointerEvent): ClickModifiers => ({
    ctrl: event.ctrlKey || event.metaKey,
    shift: event.shiftKey,
  });

  const setOverlay = (next: Partial<PointerOverlay>) => {
    Object.assign(deps.overlay, next);
    deps.requestDraw();
  };

  const setCursor = (cursor: string) => {
    if (canvas.style.cursor !== cursor) canvas.style.cursor = cursor;
  };

  const hoverCursor = (event: PointerEvent) => {
    const { x, y } = local(event);
    const block = transitionHit(x, y, tracks(), deps.viewport(), trackHeight());
    if (block) {
      const locked = tracks()[block.cut.track]?.locked;
      setCursor(block.zone !== "body" && !locked ? "ew-resize" : "");
      return;
    }
    // Transition blocks win over the volume line, as they do on press.
    const line = volumeLineHit(x, y, tracks(), deps.viewport(), trackHeight());
    if (line && !line.locked) {
      setCursor("ns-resize");
      return;
    }
    const hit = hitTest(x, y, tracks(), deps.viewport(), trackHeight());
    const locked = hit.kind === "clip" && tracks()[hit.track]?.locked;
    setCursor(hit.kind === "clip" && hit.zone !== "body" && !locked ? "ew-resize" : "");
  };

  /** Context from the drag-start state; the snapping preference is read per event for Alt. */
  const dragContext = (): Omit<DragContext, "snapping"> | null => {
    const p = project();
    if (!p) return null;
    return {
      tracks: p.tracks,
      mainTrack: p.mainTrack,
      viewport: deps.viewport(),
      playhead: playheadStore.getState().time,
      frame: frameDuration(p.settings.frameRate),
      trackHeight: trackHeight(),
      markers: p.markers.map((marker) => marker.time),
    };
  };
  const snapping = (event: PointerEvent) => useUiStore.getState().snapping && !event.altKey;

  /** A gesture whose sender remembers whether Rust accepted the last value. */
  function startDrag<V>(
    send: (value: V, phase: EditPhase) => Promise<unknown>,
    valueAt: (event: PointerEvent) => V,
    cursor: string,
  ): Drag<V> {
    const drag: Drag<V> = {
      gesture: beginGesture<V>((value, phase) =>
        send(value, phase).then(
          (result) => {
            if (phase === "update") {
              drag.lastValid = value;
              drag.blocked = false;
              setCursor(cursor);
            }
            return result;
          },
          (error: unknown) => {
            if (phase === "update") {
              drag.blocked = true;
              setCursor("not-allowed");
            }
            throw error;
          },
        ),
      ),
      valueAt,
      lastValid: null,
      blocked: false,
    };
    setCursor(cursor);
    return drag;
  }

  /** Sends `update` when the value changed since the last one. */
  let lastSent: unknown = undefined;
  function updateDrag<V>(drag: Drag<V>, event: PointerEvent) {
    const value = drag.valueAt(event);
    if (sameValue(value, lastSent)) return;
    lastSent = value;
    drag.gesture.update(value);
  }

  function finishDrag<V>(drag: Drag<V>, event: PointerEvent) {
    const final = drag.valueAt(event);
    // Commit what the timeline shows: the last accepted draft when the final value was rejected.
    const value = drag.blocked && drag.lastValid !== null ? drag.lastValid : final;
    void drag.gesture.commit(value);
  }

  const startMove = (s: Extract<State, { mode: "clip" }>): State => {
    const ctx = dragContext();
    const plan = ctx && planMove(ctx.tracks, selectionStore.getState().clips, s.hit.clip.id);
    if (!ctx || !plan) return { mode: "done" };
    const valueAt = (event: PointerEvent) => {
      const { x, y } = local(event);
      const result = moveValue(plan, { ...ctx, snapping: snapping(event) }, x - s.x0, y);
      setOverlay({ snapLine: result.snap });
      return result.value;
    };
    const drag = startDrag<MoveValue>(
      (v, phase) => commands.moveClips(plan.clips, plan.anchor, v.start, v.track, phase),
      valueAt,
      "grabbing",
    );
    return { mode: "move", drag };
  };

  const startTrim = (s: Extract<State, { mode: "clip" }>): State => {
    const ctx = dragContext();
    const edge = s.hit.zone === "start" ? "start" : "end";
    const plan = ctx && planTrim(ctx.tracks, s.hit.clip.id, edge);
    if (!ctx || !plan) return { mode: "done" };
    const valueAt = (event: PointerEvent) => {
      const result = trimValue(plan, { ...ctx, snapping: snapping(event) }, local(event).x - s.x0);
      setOverlay({ snapLine: result.snap });
      return result.time;
    };
    const drag = startDrag<number>(
      (time, phase) => commands.trimClip(plan.clip, plan.edge, time, useUiStore.getState().rippleTrim, phase),
      valueAt,
      "ew-resize",
    );
    return { mode: "trim", drag };
  };

  /**
   * Drags a clip's volume line: down is quieter, relative to the press so the line does not jump.
   * Shift gives fine steps; switching it mid-drag re-anchors at the current value.
   */
  const startVolume = (s: Extract<State, { mode: "clip" }>, line: VolumeHit): State => {
    const height = line.span.bottom - line.span.top;
    let anchor = { gain: line.gain, y: s.y0, fine: false };
    let last = line.gain;
    const valueAt = (event: PointerEvent) => {
      const { x, y } = local(event);
      if (event.shiftKey !== anchor.fine) anchor = { gain: last, y, fine: event.shiftKey };
      last = volumeDragGain(anchor.gain, y - anchor.y, height, anchor.fine);
      setOverlay({ volume: { x, y, gain: last } });
      return last;
    };
    const drag = startDrag<number>(
      (gain, phase) =>
        commands.setClipProperty([line.clip], { property: "volume", value: gain }, null, phase),
      valueAt,
      "ns-resize",
    );
    return { mode: "volume", drag };
  };

  /** Moves the selected diamonds (those on unlocked tracks) as one `moveKeyframes` gesture. */
  const startKeyDrag = (s: Extract<State, { mode: "key" }>): State => {
    const ctx = dragContext();
    const base = keyframeSelectionStore.getState().marks;
    const locked = new Set(
      ctx?.tracks.flatMap((track) => (track.locked ? track.clips.map((clip) => clip.id) : [])) ?? [],
    );
    const clips = project()?.tracks.flatMap((track) => track.clips) ?? [];
    const plan = planKeyDrag(
      clips,
      base.filter((mark) => !locked.has(mark.clip)),
    );
    if (!ctx || plan.refs.length === 0) return { mode: "done" };
    // Updates that land after a cancel must not move the selection again.
    let live = true;
    const valueAt = (event: PointerEvent) => {
      const result = keyDragOffset(plan, { ...ctx, snapping: snapping(event) }, local(event).x - s.x0);
      setOverlay({ snapLine: result.snap });
      return result.offset;
    };
    const drag = startDrag<number>(
      (offset, phase) =>
        commands.moveKeyframes(plan.refs, offset, phase).then((result) => {
          // The selected diamonds follow their keyframes.
          if (live) setKeyframeSelection(movedMarks(plan, offset, ctx.frame));
          return result;
        }),
      valueAt,
      "grabbing",
    );
    const end = () => {
      live = false;
      setKeyframeSelection(base);
    };
    return { mode: "keyDrag", drag, base, end };
  };

  /** Drags an edge of a transition: absolute durations, symmetric around the cut (§4.5). */
  const startTransitionDrag = (s: Extract<State, { mode: "transition" }>): State => {
    const ctx = dragContext();
    const transition = s.hit.cut.left.transition;
    if (!ctx || !transition || s.hit.zone === "body") return { mode: "done" };
    const edge = s.hit.zone;
    const clip = s.hit.cut.left.id;
    const valueAt = (event: PointerEvent) =>
      edgeDragDuration(
        edge,
        transition.duration,
        local(event).x - s.x0,
        ctx.viewport.flicksPerPixel,
        ctx.frame,
      );
    const drag = startDrag<number>(
      (duration, phase) => commands.setTransitionDuration(clip, duration, phase),
      valueAt,
      "ew-resize",
    );
    return { mode: "transitionDrag", drag };
  };

  const marqueeTo = (s: Extract<State, { mode: "lane" }>, event: PointerEvent) => {
    const { x, y } = local(event);
    const marquee = { x0: s.x0, y0: s.y0, x1: x, y1: y };
    const inside = clipsInRect(marquee, tracks(), deps.viewport(), trackHeight());
    const base = s.mods.ctrl || s.mods.shift ? s.before : [];
    setSelection(withLinked(tracks(), [...base, ...inside]));
    setOverlay({ marquee });
  };

  /** A plain click on an empty lane spot selects the gap there (§4.6), or clears the selection. */
  const selectGapOrClear = (s: Extract<State, { mode: "lane" }>) => {
    const track = s.track === null ? undefined : tracks()[s.track];
    const at = Math.max(0, xToTime(s.x0, deps.viewport()));
    if (track && gapOnTrack(track, at)) setGapSelection({ track: track.id, at });
    else clearSelection();
  };

  const reset = () => {
    state = { mode: "idle" };
    lastSent = undefined;
    setCursor("");
    if (deps.overlay.marquee !== null || deps.overlay.snapLine !== null || deps.overlay.volume !== null)
      setOverlay({ marquee: null, snapLine: null, volume: null });
  };

  const onPointerDown = (event: PointerEvent) => {
    if (event.button !== 0 || state.mode !== "idle") return;
    const { x, y } = local(event);
    canvas.setPointerCapture(event.pointerId);
    const hit = hitTest(x, y, tracks(), deps.viewport(), trackHeight());
    const press: Press = {
      x0: x,
      y0: y,
      mods: modifiers(event),
      before: selectionStore.getState().clips,
    };
    const mark =
      hit.kind === "ruler"
        ? null
        : keyframeHit(x, y, tracks(), new Set(press.before), deps.viewport(), trackHeight());
    if (mark) {
      setKeyframeSelection(pressMarks(keyframeSelectionStore.getState().marks, mark, press.mods));
      state = { mode: "key", mark, ...press };
      return;
    }
    // A plain press elsewhere on the lanes drops the selected diamonds.
    if (hit.kind !== "ruler" && !press.mods.ctrl && !press.mods.shift) clearKeyframeSelection();
    const block = hit.kind === "ruler" ? null : transitionHit(x, y, tracks(), deps.viewport(), trackHeight());
    if (block) {
      setCutSelection({ clip: block.cut.left.id });
      state = { mode: "transition", hit: block, locked: tracks()[block.cut.track]?.locked ?? true, ...press };
      return;
    }
    if (hit.kind === "ruler") {
      const time = markerTimeAt(x) ?? rulerTime(x);
      state = { mode: "seek", last: time, moved: false };
      seekTo(time, "exact");
    } else if (hit.kind === "clip") {
      setSelection(pressSelection(tracks(), press.before, hit.clip.id, press.mods));
      const line = volumeLineHit(x, y, tracks(), deps.viewport(), trackHeight());
      state = {
        mode: "clip",
        hit,
        locked: tracks()[hit.track]?.locked ?? true,
        volume: line && !line.locked ? line : null,
        ...press,
      };
    } else {
      state = { mode: "lane", marquee: false, track: hit.track, ...press };
    }
  };

  const onPointerMove = (event: PointerEvent) => {
    if (!canvas.hasPointerCapture(event.pointerId)) {
      if (state.mode === "idle") hoverCursor(event);
      return;
    }
    const s = state;
    switch (s.mode) {
      case "seek": {
        const time = rulerTime(local(event).x);
        state = { ...s, last: time, moved: true };
        seekTo(time, "scrub");
        return;
      }
      case "clip": {
        const { x, y } = local(event);
        if (s.locked || !pastThreshold(x - s.x0, y - s.y0)) return;
        state = s.volume ? startVolume(s, s.volume) : s.hit.zone === "body" ? startMove(s) : startTrim(s);
        onPointerMove(event);
        return;
      }
      case "transition": {
        const { x, y } = local(event);
        if (s.locked || s.hit.zone === "body" || !pastThreshold(x - s.x0, y - s.y0)) return;
        state = startTransitionDrag(s);
        onPointerMove(event);
        return;
      }
      case "key": {
        const { x, y } = local(event);
        if (s.mark.locked || !pastThreshold(x - s.x0, y - s.y0)) return;
        state = startKeyDrag(s);
        onPointerMove(event);
        return;
      }
      case "keyDrag":
        if (!s.drag.gesture.active) {
          // Escape or blur cancelled it: the keyframes are back, and so is the selection.
          s.end();
          state = { mode: "done" };
          setOverlay({ snapLine: null });
          setCursor("");
          return;
        }
        updateDrag(s.drag, event);
        return;
      case "lane": {
        const { x, y } = local(event);
        if (!s.marquee && !pastThreshold(x - s.x0, y - s.y0)) return;
        state = { ...s, marquee: true };
        marqueeTo(s, event);
        return;
      }
      case "move":
      case "trim":
      case "volume":
      case "transitionDrag":
        if (!s.drag.gesture.active) {
          state = { mode: "done" };
          setOverlay({ snapLine: null, volume: null });
          setCursor("");
          return;
        }
        // Split so TypeScript infers each drag's value type.
        if (s.mode === "move") updateDrag(s.drag, event);
        else updateDrag(s.drag, event);
        return;
      default:
        return;
    }
  };

  const onPointerUp = (event: PointerEvent) => {
    if (event.button !== 0) return;
    const s = state;
    if (s.mode === "seek") {
      // The drag ends on the exact frame; a plain click already sent it.
      if (s.moved) seekTo(rulerTime(local(event).x), "exact");
    } else if (s.mode === "clip") {
      // A plain click on a trim zone next to a cut selects the cut (task 0550); a drag trims.
      const cut =
        s.hit.zone === "body" || s.mods.ctrl || s.mods.shift
          ? null
          : cutAtEdge(tracks(), s.hit.track, s.hit.clip.id, s.hit.zone);
      if (cut) setCutSelection({ clip: cut.left.id });
      else setSelection(clickSelection(tracks(), s.before, s.hit.clip.id, s.mods));
    } else if (s.mode === "lane" && !s.marquee) {
      if (!s.mods.ctrl && !s.mods.shift) selectGapOrClear(s);
    } else if (s.mode === "move") {
      finishDrag(s.drag, event);
    } else if (s.mode === "trim" || s.mode === "volume" || s.mode === "transitionDrag") {
      finishDrag(s.drag, event);
    } else if (s.mode === "key") {
      // A plain click selects just this diamond and puts the playhead on it.
      if (!s.mods.ctrl && !s.mods.shift) {
        setKeyframeSelection([{ clip: s.mark.clip, time: s.mark.time }]);
        const clip = project()?.tracks[s.mark.track]?.clips.find((c) => c.id === s.mark.clip);
        if (clip) seekTo(clip.start + s.mark.time, "exact");
      }
    } else if (s.mode === "keyDrag") {
      if (!s.drag.gesture.active) s.end();
      else {
        const final = s.drag.valueAt(event);
        const value = s.drag.blocked && s.drag.lastValid !== null ? s.drag.lastValid : final;
        const end = s.end;
        void s.drag.gesture.commit(value).then((ok) => {
          if (!ok) end();
        });
      }
    }
    reset();
    if (canvas.hasPointerCapture(event.pointerId)) canvas.releasePointerCapture(event.pointerId);
  };

  /** Capture lost (another window, a system dialog) or pointer cancelled: abandon the gesture. */
  const onLost = () => {
    const s = state;
    if (s.mode === "move" || s.mode === "trim" || s.mode === "volume" || s.mode === "transitionDrag")
      void s.drag.gesture.cancel();
    if (s.mode === "keyDrag") {
      void s.drag.gesture.cancel();
      s.end();
    }
    if (s.mode === "seek" && s.moved) seekTo(s.last, "exact");
    if (s.mode !== "idle") reset();
  };

  canvas.addEventListener("pointerdown", onPointerDown);
  canvas.addEventListener("pointermove", onPointerMove);
  canvas.addEventListener("pointerup", onPointerUp);
  canvas.addEventListener("pointercancel", onLost);
  canvas.addEventListener("lostpointercapture", onLost);
  return () => {
    onLost();
    canvas.removeEventListener("pointerdown", onPointerDown);
    canvas.removeEventListener("pointermove", onPointerMove);
    canvas.removeEventListener("pointerup", onPointerUp);
    canvas.removeEventListener("pointercancel", onLost);
    canvas.removeEventListener("lostpointercapture", onLost);
  };
}
