# Design: direct manipulation in the preview

- **Status:** Proposed (task 0360). After implementation this file is a record, not a spec.
- **Date:** 2026-11-29
- **Features:** F1.64 (drag to move, corner handles to scale, handle to rotate), F1.65 (selecting
  in the preview selects the clip), F1.66 (snapping guides: centre, edges).
- **Builds on:** ADR-0005 (rule 4 airspace, amendment 2026-11-22 §4 engine overlays, amendment
  2026-11-29 pointer input), ADR-0006 (gestures), `render-graph.md` §4.1 (`LayerPlan.transform`)
  and §8 (present pass, zoom and pan), `timeline-editing.md` §3.6 (`VisualProps`), §4.10
  (`SetClipProperty`), §6.1 (selection is UI state) and §6.2 (snapping in the UI), task 0350
  (which fills `LayerPlan.transform` and `crop` from the props).
- **Input amendment (2026-12-15):** on Windows `HTTRANSPARENT` failed on hardware (the webview
  receives nothing over the native window); the input path is now ADR-0005 amendment 2026-12-15
  (§6.1 below). macOS is unchanged.
- **ADR:** ADR-0005 amendment 2026-11-29 closes its open question on pointer input. No new ADR:
  no `CLAUDE.md` rule changes (no model logic in TypeScript, no frames over IPC, the overlay is
  drawn after the shared graph so export never contains it).

## Decisions

| Topic | Decision | Rejected (why) |
|---|---|---|
| Pointer input | The UI owns the interaction and the gesture lifecycle in one state machine (`pointer.ts`, DOM pointer events), like the timeline's. macOS: the view's `hitTest:` returns nil, so the DOM receives input directly. Windows (amendment 2026-12-15): the child window captures the mouse and the shell emits `preview-pointer`; an input adapter re-dispatches it as DOM events on the preview slot and mirrors the CSS cursor to `set_preview_cursor` (§6.1). *(The original `HTTRANSPARENT` pass-through failed on hardware.)* | The engine hit-testing and issuing edits from the window procedure (a second gesture driver next to `gesture.ts`, keyboard focus outside the webview); the window procedure only maps messages |
| Geometry for the UI | The engine **publishes the layout of the frame on screen** (`preview-layout` event, `get_preview_layout`): per layer the clip id, the visible quad's four corners and the pivot, in preview-window pixels, plus the canvas rectangle and the rotation handle position | Engine-side hit-test and drag commands (`preview_hit_test`, `preview_drag`): an awaited round trip per pointer move for cursor feedback, and either two round trips per drag update or a Rust gesture driver |
| Drag math | In the UI, as **pure view math** on the published layout: the inverse of the present mapping (uniform window-pixel scale) applied to the documented property units. Rust keeps the composition (fit, crop, scale, rotation, flip, position) in `build_plan`; the UI never rebuilds a transform | Rust drag math (see above); the UI reconstructing `LayerPlan.transform` from `VisualProps` (duplicates `build_plan`, the actual model-logic leak) |
| Handles and guides | Drawn by the engine in the present pass, in window pixels, after the shared graph (ADR-0005 amendment 2026-11-22 §4). The UI sends the selection and the guides with one fire-and-forget command | A DOM layer over the preview (impossible: ADR-0005 rule 4) |
| Who gets handles | The engine decides from the selection: handles when exactly one selected clip has a layer at the frame and its track is unlocked; an outline on every selected clip with a layer. The result is in the layout, so the UI hit-tests exactly what is drawn | The UI choosing the handle clip (a loop: it needs the layout to choose, the layout needs the choice) |
| Scale pivot | The clip centre (centre-anchored, as consumer editors usually do); corner drags never change the position | Opposite-corner anchoring (also writes position, two properties per update) |
| Modifiers | Shift: rotation snaps to 15°, corner drags scale freely, a move is constrained to one axis. Alt: no snapping (the timeline's convention, §6.2) | Ctrl to disable snapping (the timeline uses Alt; one convention) |
| Stacked layers | A press inside the selected layer acts on it, even under another layer; otherwise the top-most layer under the pointer is selected. Buried clips are selected on the timeline | Alt-click cycling (Alt means "no snapping"; YAGNI) |
| Playback | Manipulation only while paused. A press on the picture while playing pauses and does nothing else. No overlay is drawn during playback, and no layout is published | Dragging while playing (the layer moves under the pointer with keyframes later, the layout changes every frame) |

## 1. Goal and non-goals

**Goal.** With the playhead on a frame, the user clicks a picture in the preview to select its
clip (the timeline and inspector follow), drags it to move it, drags a corner to scale it and
drags the rotation handle to rotate it. While moving, the layer snaps to the canvas centre and
edges and to other layers' edges and centres, with guide lines. Every drag is one undo step and
ends with exactly the values the inspector shows.

**Non-goals.** Crop handles in the preview (F1.74 stays an inspector feature in 0350), edge
(side) handles, multi-layer moves (`SetClipProperty` sets one absolute value on all its clips),
keyboard nudging in the preview, snapping while scaling or rotating (other than Shift 15°),
hover highlights, a preview snapping toggle, text editing on the canvas (0510), safe-area guides.

## 2. User flow

| Input over the picture (paused) | Effect |
|---|---|
| Press on a handle of the handle clip | Starts a scale (corner) or rotate (rotation handle) gesture after `DRAG_THRESHOLD` (3 CSS px) |
| Press inside the selected layer | Keeps the selection; a drag past the threshold moves it |
| Press on another layer | Selects the top-most layer's clip at once (link group expanded, like a timeline click); a drag moves it |
| Press on no layer (canvas background, letterbox) | Clears the selection; when zoomed, a drag pans (0340) |
| Middle-button drag | Pans when zoomed, always (0340) |
| Ctrl+wheel | Zooms (0340); ignored during a manipulation gesture |
| Shift during a drag | Move: one axis. Scale: free (non-uniform along the layer's axes). Rotate: 15° steps |
| Alt during a move | No snapping, no guides |
| Escape during a drag | Cancels it (the clip returns to where it was); full screen stays (the gesture's capture-phase handler prevents the default) |
| Pointer up | Commits: one history entry, label `setClipProperty` |
| Press while playing | Pauses playback only |

- **Locked tracks:** their clips can be selected (outline only, no handles); a drag does nothing and
  shows the `not-allowed` cursor.
- **Cursors** (CSS on the picture element): `move` over a selectable layer, `nwse-resize` /
  `nesw-resize` on corners (by the on-screen diagonal), a rotate cursor (inline SVG, else `grab`)
  on the rotation handle, `grab` / `grabbing` for panning as today.
- **Full screen and zoom/pan** need nothing special: the layout is in window pixels for the current
  view, and handle sizes are in logical pixels.
- **Source preview** (a media item played alone, F1.17): the layout has no layers, so nothing is
  selectable.
- **Undo:** each drag is one `setClipProperty` entry; a click that only selects records nothing.

## 3. Model changes (`app-core`)

None. The gesture sends `PropertyValue::Position`, `Scale` or `Rotation` through the existing
`set_clip_property(clips, value, phase)` (task 0370) with `clips = [the layer's clip]`.
`Project::validate` ranges stay as they are; the UI clamps scale to `0.01 ..= CLIP_SCALE_MAX`
(`app_core::props::MAX_SCALE`, exported as a binding constant if 0350 has not done so already), so
updates never fail with `InvalidValue`. Position and rotation are unbounded finite values.

## 4. IPC changes

```rust
// src-tauri/src/ipc/types.rs

/// A point in preview-window pixels (physical, origin at the child window's top left).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, specta::Type)]
pub struct PreviewPoint { pub x: f32, pub y: f32 }

/// A rectangle in preview-window pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, specta::Type)]
pub struct PreviewBox { pub x: f32, pub y: f32, pub width: f32, pub height: f32 }

/// What the engine draws over the picture while paused (ADR-0005 amendment 2026-11-22 §4).
#[derive(Debug, Clone, PartialEq, Default, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PreviewOverlay {
    /// The selection. Clips without a layer at the frame are ignored.
    pub selected: Vec<ClipId>,
    /// Snapping guides of the current drag, in canvas pixels; empty otherwise.
    pub guides: Vec<PreviewGuide>,
    /// The webview's devicePixelRatio: logical to window pixels for line and handle sizes.
    pub pixel_ratio: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, specta::Type)]
#[serde(tag = "axis", rename_all = "camelCase")]
pub enum PreviewGuide { Vertical { x: f32 }, Horizontal { y: f32 } }

/// The layout of the frame on screen, for hit-testing and drag math in the UI.
#[derive(Debug, Clone, PartialEq, Default, Serialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct PreviewLayout {
    /// Where the canvas is drawn (`present_rect`); its width is one canvas width in window pixels.
    pub canvas_rect: PreviewBox,
    /// Bottom to top, as composited. Empty for a source preview and before the first frame.
    pub layers: Vec<PreviewLayer>,
    /// The clip with handles and its rotation handle; corner handles are its layer's corners.
    pub handles: Option<PreviewHandles>,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PreviewLayer {
    pub clip: ClipId,
    /// The visible (cropped) quad: the images of the unit-quad corners (0,0), (1,0), (1,1), (0,1)
    /// (top left, top right, bottom right, bottom left of the upright source; flip and rotation
    /// can put them anywhere on screen).
    pub corners: [PreviewPoint; 4],
    /// The canvas point that scale and rotation keep fixed: the clip centre after position.
    pub pivot: PreviewPoint,
    /// The clip's track is locked.
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
pub struct PreviewHandles { pub clip: ClipId, pub rotate: PreviewPoint }
```

| Command / event | Signature | Notes |
|---|---|---|
| `set_preview_overlay` | `fn set_preview_overlay(state: State<AppState>, overlay: PreviewOverlay)` | Fire-and-forget, infallible, like `set_preview_view` (ADR-0003 §10). Sent on selection change, on every guide change during a move (at most once per animation frame) and at start-up / webview reload. Non-finite guide values and `pixel_ratio` outside 0.5..=8 are clamped (1.0) |
| `get_preview_layout` | `fn get_preview_layout(state: State<AppState>) -> PreviewLayout` | The last published layout (start-up, webview reload); `Default` without an engine |
| `preview-layout` | `PreviewLayout` | From the render thread, only while paused: after a draw or present whose layout differs (`PartialEq`) from the last one published, so at most once per composite. About 150 bytes per layer |

No new errors. `set_clip_property`, `cancel_gesture` and `pause_playback` are used as they are.

## 5. Engine impact

- **`render/overlay.rs` (new, pure parts unit-tested without a GPU):**
  - `layout(plan, project, present_rect, overlay) -> PreviewLayout`: maps each layer's visible
    quad and pivot from canvas pixels into window pixels with `present_rect`
    (`window = rect.xy + canvas_px x rect.w / canvas.w`), looks up `locked` from the clip's track,
    and picks the handle clip (exactly one selected clip with a layer, unlocked). The rotation
    handle sits 24 logical px beyond the midpoint of the edge `corners[0]-corners[1]`, away from
    the pivot.
  - The visible quad and the pivot come from one helper next to the layer pass
    (`LayerPlan::visible_quad()`, `LayerPlan::pivot()`), so the layer shader, hit-testing and the
    handles cannot disagree. 0350 defines how `transform` and `crop` combine; this task only reads
    them. Requirement on 0350's composition (pinned by the tests in §9): `canvas = centre +
    position x canvas + R(rotation) x S(scale) x F(flip) x fitted local offset`, so rotation turns
    clockwise on screen with or without flip, and scale acts along the layer's own axes about the
    pivot.
  - `tessellate(layout, overlay, pixel_ratio) -> Vec<OverlayVertex>`: solid-colour triangles in
    window pixels. Outline 1 logical px white with a 1 px dark halo on every selected layer;
    8 x 8 logical px white squares with a dark border on the four corners and a 10 px circle
    (16-segment fan) plus a 1 px stem for the rotation handle; guides 1 logical px, magenta, across
    the canvas rectangle.
  - `OverlayPass`: one pipeline, `render/shaders/overlay.wgsl` (engine-internal like
    `present.wgsl`, not an effect: it is editing chrome, not timeline content), drawing the vertex
    list into the surface with `LoadOp::Load` after `PresentPass::encode_rect`.
- **Preview thread (`preview.rs`):** a `SetOverlay(PreviewOverlay)` message. While paused, a
  changed overlay or view needs a **present without a composite** (the last canvas, then the
  overlay); today an unchanged plan skips acquire and present, so the idle path gains a
  "present again" flag. The layout describes the canvas on screen (the last composited plan, also
  while a missing frame holds the previous canvas). It is stored in an `ArcSwap<PreviewLayout>`
  (for `get_preview_layout`) and handed to a new `on_layout` callback in `PreviewSetup`; the shell
  emits `preview-layout`. During playback the overlay is not drawn and nothing is published; the
  first paused draw publishes again.
- **Export parity:** the overlay exists only in the preview's present path. The compositor, the
  offline output pass and `OfflineRenderer` are untouched, so export and golden frames cannot
  contain it.
- **Audio, decode, caches:** no impact.

## 6. UI impact

- **`features/preview/manipulate.ts` (new, pure):** `toWindow(event, slotBox, dpr)`;
  `hitLayer(layout, point, selected)` (selected-layer priority, then top-most; point in convex
  quad); `hitHandle(layout, point, dpr)` (corners and rotation handle, 8 CSS px radius); the values:
  - move: `position = start + (dx / canvasRect.width, dy / canvasRect.height)`; Shift keeps the
    larger axis only;
  - uniform scale: `k = |p - pivot| / |p0 - pivot|`, `scale = start x k` on both axes, with `k`
    clamped so both components stay in `0.01 ..= CLIP_SCALE_MAX` in magnitude (signs kept);
  - free scale (Shift): local axes `ax = unit(c1 - c0)`, `ay = unit(c3 - c0)`;
    `scale.x = start.x x dot(p - pivot, ax) / dot(p0 - pivot, ax)`, same for y; a ratio at or below
    zero clamps to the minimum (a drag through the pivot never flips; flip is its own property);
  - rotate: `rotation = start + unwrap(atan2(p - pivot) - atan2(p0 - pivot))` in degrees (y down,
    so clockwise is positive like the model); Shift rounds the result to 15°;
  - snapping (move only): candidates are the dragged layer's axis-aligned bounding box at the
    press (left, centre, right / top, middle, bottom) shifted by the drag; targets are the canvas
    rectangle's edges and centre lines and the other layers' boxes; per axis the closest pair
    within 6 CSS px x dpr wins; guides are every target the snapped box touches, converted to
    canvas pixels (`(x - canvasRect.x) x canvas.width / canvasRect.width`).

  This is view math on engine-produced screen geometry plus the documented units of
  `timeline-editing.md` §3.6; no transform is rebuilt in TypeScript.
- **`features/preview/pointer.ts` (new):** the state machine of §10.2, replacing the pan handling in
  `usePreviewViewInput` (`PreviewArea.tsx`). It holds the press-time layout, start values (from
  `projectStore`) and drives `startPointerGesture` with
  `send: (value, phase) => commands.setClipProperty([clip], value, phase)`.
  *Keyframes (task 0520, amended 2026-12-15):* a drag of a keyframed position / scale / rotation
  starts from the values `evaluateClip` gives at the playhead and sends the playhead as `at` (it
  writes or adds the keyframe there, as the inspector's `propertySender` does); static ones send
  `at: null`.
- **`features/preview/overlaySync.ts` (new):** sends `setPreviewOverlay` when `selectionStore`
  changes, when the guides change (coalesced per animation frame) and from `syncPreviewSettings`.
- **Stores:** the latest `PreviewLayout` lives in `previewStore` (from `getPreviewLayout` at start-up
  and the `preview-layout` event). Selection stays in `selectionStore`; a preview click uses the
  timeline's click rule from `selection.ts` (link group).
- Nothing is drawn in the DOM over the preview.

### 6.1 Native input on Windows (ADR-0005 amendment 2026-12-15)

The contract (`PreviewPointer`, `PreviewPointerKind`, `PreviewCursor`, `set_preview_cursor`) is in
the amendment. The UI side:

- **`features/preview/nativeInput.ts` (new):** `attachNativeInput(slot, picture)`, attached by
  `NativePreviewSlot` when `previewMode` is `native` and `!isMac()`. For each `preview-pointer`:
  - client position: `clientX = (round(slotRect.left x dpr) + x) / dpr` (the slot's physical
    origin as `set_preview_rect` reported it), same for `y`;
  - `down` / `move` / `up` / `cancel` → `PointerEvent` `pointerdown` / `pointermove` /
    `pointerup` / `pointercancel` with `pointerId: 1`, `pointerType: "mouse"`, `isPrimary: true`,
    `button` (`-1` for `move`), `buttons`, the modifiers, `bubbles: true`, `cancelable: true`;
  - `wheel` → `WheelEvent` (`deltaY`, `deltaMode: 0`, modifiers, `cancelable: true`);
  - `dblclick` → `MouseEvent` `dblclick` (`detail: 2`, button 0);
  - on `down` it first blurs `document.activeElement` (what a DOM press would do), so a focused
    inspector field commits and shortcuts reach the window.

  Dispatched on the slot, the events bubble to the picture element `attachPreviewPointer` listens
  on. A `MutationObserver` on the picture element's `style` attribute maps `style.cursor` to
  `setPreviewCursor` when it changes: `""`/unknown → `default`, `move`, `crosshair`, `grab`,
  `grabbing`, `ew-resize` → `ewResize`, `ns-resize` → `nsResize`, `nwse-resize`, `nesw-resize`,
  `not-allowed` → `notAllowed`, a `url(...)` value (the rotation cursor) → `rotate`.
- **`pointer.ts`:** one change: `setPointerCapture` / `releasePointerCapture` only when
  `event.isTrusted` (CDP and macOS input are trusted; the adapter's events are not, and the shell
  already holds the native capture). `lostpointercapture` never fires for adapter events; a lost
  native capture arrives as `pointercancel`.

## 7. Project file

No change. `schemaVersion` stays; no fixture.

## 8. Performance budget

- 1080p30, 4 tracks, one overlay selected, paused, on the Iris Xe: a corner or move drag keeps the
  handles on the picture within 2 frames of the pointer, with no present slower than 16.7 ms.
  Measured with the `preview present rate` debug log during a 5 s drag.
- The overlay pass costs under 0.2 ms on the iGPU (under 200 vertices); `layout()` is O(layers)
  and allocation-light (one `Vec` per publish, only when it changed).
- Idle stays idle: with nothing changing, no layout is published and nothing is presented
  (`--smoke-test` keeps `idle_presents=0`).

## 9. Test plan

- **Engine unit (`overlay.rs`):** `layout()` at fit, at 200 % with pan, with rotation 90°, with crop
  and flips; pivot; locked flag; handle clip only for exactly one unlocked selected layer; empty for
  a source preview. `tessellate()` vertex positions and counts for handles and guides.
- **Engine property tests (proptest), the contract the UI math relies on:** for random props,
  changing position by `d` moves every published corner by `d x canvasRect` size; multiplying scale
  by `k` (uniform) scales every corner's offset from the pivot by `k`; a per-axis factor scales the
  offsets' components along `unit(c1 - c0)` and `unit(c3 - c0)`; adding `θ` to rotation rotates the
  offsets by `θ` clockwise, with and without flip. These fail if 0350's composition breaks §5.
- **WARP pixel test (`render/view.rs` style, render-graph §12):** an offscreen present of a known
  plan with a selected layer and a guide: handle pixels white at the corners, guide magenta, the
  picture unchanged elsewhere; the same plan through `OfflineRenderer` has no overlay pixels.
- **Vitest:** `manipulate.ts` against synthetic layouts built by the same contract (move, uniform
  and free scale, clamping, rotation unwrap past ±180° and Shift 15°, snapping to canvas centre,
  edges and another layer, Alt off); `pointer.ts` (press selects top-most, selected-layer priority,
  threshold, one commit per drag, Escape cancels, locked drag refused, press while playing pauses,
  zoomed empty-area drag pans, middle drag pans); `overlaySync.ts` coalescing.
- **Shell:** `set_preview_overlay` clamps non-finite input; `get_preview_layout` without an engine.
- **Manual (`pnpm dev`, Windows):** step 0 of §11; then move, scale, rotate, snap, undo, Escape, at
  fit, at 200 % and in full screen.
- **Native input (amendment 2026-12-15):** Rust unit tests for the pure mappings (message,
  `wParam`, `lParam` → `PreviewPointer`: kinds, DOM button numbering and `buttons` bitmask,
  modifiers, wheel sign and scale, the double-click sequence, release-by-self not cancelling; and
  `PreviewCursor` → `IDC_*`). Vitest for `nativeInput.ts` (coordinate conversion at dpr 1 and 1.25,
  event types and fields, blur on `down`, cursor mirror incl. the `url(...)` rotate value) and for
  `pointer.ts` with untrusted events (no `setPointerCapture`). CDP cannot reach the native path, so
  `docs/testing-e2e.md` §4 has a real-mouse row (select, move, eyedropper, Ctrl+wheel, cursor).

## 10. Diagrams

### 10.1 A move drag

```mermaid
sequenceDiagram
    participant UI as UI pointer.ts
    participant IPC as Tauri commands
    participant AS as AppState (main thread)
    participant PT as preview-render thread
    PT-->>UI: preview-layout (paused frame)
    UI->>UI: pointerdown: hitLayer, select clip
    UI->>IPC: setPreviewOverlay(selected)
    IPC->>PT: SetOverlay
    PT-->>UI: preview-layout with handles
    loop each animation frame while dragging
        UI->>UI: position = start + delta, snap
        UI->>IPC: setClipProperty(position, update)
        IPC->>AS: gesture update, publish snapshot
        AS->>PT: SnapshotChanged
        UI->>IPC: setPreviewOverlay(guides)
        PT->>PT: composite, present, overlay pass
        PT-->>UI: preview-layout
    end
    UI->>IPC: setClipProperty(position, commit)
    IPC->>AS: one history entry
    UI->>IPC: setPreviewOverlay(no guides)
```

### 10.1a Windows input path (amendment 2026-12-15)

```mermaid
sequenceDiagram
    participant OS as Windows
    participant WP as CutframePreview wndproc (main thread)
    participant SH as Shell (tauri-specta event)
    participant AD as nativeInput.ts
    participant PO as pointer.ts
    participant IPC as Tauri commands
    OS->>WP: WM_LBUTTONDOWN
    WP->>WP: SetCapture
    WP->>SH: PreviewPointer { kind: down, x, y }
    SH-->>AD: preview-pointer
    AD->>PO: synthetic pointerdown on the slot (bubbles)
    PO->>PO: hit-test layout, select, start gesture
    PO->>AD: style.cursor = "move" (observed)
    AD->>IPC: setPreviewCursor(move)
    OS->>WP: WM_MOUSEMOVE ... WM_LBUTTONUP
    WP->>WP: ReleaseCapture (no cancel)
    WP->>SH: move ..., up
    SH-->>AD: preview-pointer
    AD->>PO: pointermove ..., pointerup (commit)
```

### 10.2 Pointer states over the picture

```mermaid
stateDiagram-v2
    [*] --> idle
    idle --> pausing: press while playing
    pausing --> idle: pausePlayback sent
    idle --> pressed: press on layer or handle
    idle --> panning: press on no layer when zoomed, or middle button
    idle --> idle: press on no layer at fit (clear selection)
    pressed --> idle: release before threshold (selection only)
    pressed --> moving: past threshold on a layer
    pressed --> scaling: past threshold on a corner
    pressed --> rotating: past threshold on the rotation handle
    pressed --> idle: locked track
    moving --> idle: release (commit) or Escape, blur, lost capture (cancel)
    scaling --> idle: release (commit) or Escape, blur, lost capture (cancel)
    rotating --> idle: release (commit) or Escape, blur, lost capture (cancel)
    panning --> idle: release
```

## 11. Task breakdown

0360 starts after 0350 has landed (`build_plan` fills `transform` and `crop`).

0. **Check (user or frontend, `pnpm dev`):** over the native preview, a press, pointer moves, Ctrl+wheel
   and a CSS cursor reach the webview (this is also the open F1.62 manual check). If they do not,
   stop and switch to the fallback in ADR-0005 amendment 2026-11-29 before step 1.
   *(Done 2026-12-15: they do not on Windows. Fallback tasks, in order:)*
   - **backend:** `PreviewPointer` event, `set_preview_cursor`, the window procedure (§6.1,
     ADR-0005 amendment 2026-12-15) with unit tests for the pure mappings; `pnpm bindings`;
     update `docs/architecture/05` and `07`.
   - **frontend:** `nativeInput.ts`, the `isTrusted` capture guard in `pointer.ts`, Vitest; update
     `docs/architecture/08`.
   - **Manual pass** with a real mouse (`docs/testing-e2e.md` §4 row 6).
1. **backend:** `LayerPlan::visible_quad` / `pivot`, `overlay::layout`, unit and property tests (§9).
2. **backend:** `tessellate`, `OverlayPass` + `overlay.wgsl`, `SetOverlay`, present-without-composite
   while paused, overlay off during playback; WARP pixel test and the `OfflineRenderer` check.
3. **backend:** layout publishing (`ArcSwap`, `on_layout`), the shell's `preview-layout` event,
   `set_preview_overlay`, `get_preview_layout`, the `CLIP_SCALE_MAX` constant if missing;
   `pnpm bindings`; tell the frontend what changed. Update `docs/architecture/05` and `07`.
4. **frontend:** `manipulate.ts` with Vitest.
5. **frontend:** `pointer.ts`, `overlaySync.ts`, layout in `previewStore`, cursors, the new pan rules in
   `PreviewArea.tsx`; Vitest. Update `docs/architecture/08` and the F1.62, F1.64–F1.66 catalog rows.
6. **Manual pass** in `pnpm dev` (§9), then `pnpm check`.

## Risks

- **`HTTRANSPARENT` pass-through failed on hardware (2026-12-15).** WebView2's input window lives in
  `msedgewebview2.exe`, not on the main thread, so nothing reached the DOM. Replaced on Windows by
  native input (§6.1, ADR-0005 amendment 2026-12-15).
- **Native `move` rate.** No coalescing in the shell; a 1000 Hz mouse can send about 1000 events a
  second. The fallback (drop duplicates, then one `move` per 4 ms) is in the amendment.
- **Layout one frame behind the model.** A press right after an inspector edit could use the
  previous frame's quad. The window is one frame; the drag computes absolute values from the model's
  start values, so the result is still exact. No revision is carried (YAGNI).
- **0350 composition order.** If 0350 applies flip after rotation, the rotate handle would turn
  against the pointer on flipped clips; the property tests in §9 catch it.
