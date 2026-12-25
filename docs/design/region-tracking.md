# Design: track any object, and let effects, text and stickers follow it

- **Status:** Proposed (task 0766). After implementation this file is a record, not a spec.
- **Date:** 2026-12-16
- **Features:** F3.38 (attach text/sticker/effect to a moving object), F3.39 (tracked privacy
  blur: plates and any region; faces shipped in 0765, choosing among them in 0775, §14).
- **Builds on:** `face-tracking.md` (phase 1: `RegionTrack`, `region_keyframes`, `AddFaceBlurs`,
  `analysis_frames`, the job pattern; its §13 sketch is replaced by this file),
  `preview-manipulation.md` (engine-drawn overlay, `PreviewLayout`, `pointer.ts`, native input on
  Windows), `compositing.md` §5 (mask overlay: the source-UV → window mapping the UI already
  inverts with `uvAt`), `render-graph.md` §4.1 (layer placement), `effects.md` §5.2 (clip effects
  run in source space).
- **Decision records:** ADR-0013 amendment 2026-12-16 (a classical NCC region tracker in
  `crates/vision`, no model, no new dependency; tracked regions are document data stored in the
  project). ADR-0002 (schema bump to v15), ADR-0003, ADR-0004, ADR-0005, ADR-0006.

## Decisions

| Topic | Decision | Rejected (why) |
|---|---|---|
| Where a track lives | **Stored in the project** as a `TrackedRegion` of a **media asset** (`Project.tracked_regions`, schema v15), in media time and source space. Track once, use it for a blur, a title and a sticker; survives save, split, trim and speed changes | Not stored, every use re-tracks (needs the box again); stored on the clip (split, duplicate and paste would have to copy it); in the preview cache (a user-drawn track cannot be regenerated, so it is document data, ADR-0002 §5) |
| What a follower gets | **Baked keyframes** (position of a clip, or the point param of an effect), one undo step, editable like any keyframe | A live link re-evaluated by the render graph (a new model concept, dangling links on delete, the render graph would need the source clip of another layer, the inspector could not show the keys) |
| Re-baking | Run **Follow** again: it replaces the follower's position keys, with the offset taken from where the follower is at the playhead. No link is remembered | Remembering `follow: {region, offset}` on the clip to re-bake automatically (hidden state, stale after any edit; YAGNI) |
| Mapping source → canvas | **One function in `app-core`** (`placement::source_placement`), moved out of `engine::render::plan` (`place`, `place_box`, `fit_size`, `Affine2`); the render graph, the mask overlay and Follow call it | A second copy of the placement maths in `app-core` or in TypeScript (drift between what is drawn and where the follower goes) |
| Tracker | Classical **zero-mean NCC template matching on a grey pyramid** with constant-velocity prediction, an adaptive template anchored to the first one, a 3-step scale search, and a lost state (§5) | A learned tracker (a model and an ADR; overkill); optical flow / KLT (fragile on low texture, more code); mean-shift on colour (drifts to similar colours) |
| Direction | **Both ways** from the frame the box was drawn on, over the clip's used source range. Backward decoding is done in 2 s chunks decoded forward | Forward only (the user would have to find the first frame where the object is well visible) |
| Frame rate | Every source frame up to 30 per **timeline** second (§5.1) | The 1/15 s face grid (template matching needs small steps between frames; detection did not) |
| Box drawing | An armed mode in `pointer.ts` (like the eyedropper): drag on the picture, the **engine draws** the box; **tracking starts on release** | A DOM rectangle over the preview (impossible, ADR-0005 rule 4); a box with handles and a separate "Start" button (one more gesture for no gain; a bad box is undone and redrawn) |
| When lost | Bridge misses up to 0.5 s; then **stop that direction and keep what was tracked**; the report says which part of the clip is covered | Asking the user to fix it mid-job; extending past the loss by prediction (wrong keys look worse than held ones) |
| Which effects can follow | Every clip effect on the **tracked clip itself** with a `point` param (today `privacy-blur`, `mask`, `fisheye`, `kaleidoscope`, `zoom-pulse`): its point follows the object; `privacy-blur` and `mask` also take the size | Effects on adjustment clips or other clips (canvas space, another mapping; not asked for) |
| Faces as regions | Optional (§11 step B6, cut first): "Find faces" stores phase-1 face tracks as `TrackedRegion`s of kind `face` (no blur), so a face can be followed by a sticker | Picking one detected face in the preview (needs a face list overlay; the stored list does the same) |

## 1. Goal and non-goals

**Goal.** With a video clip selected and the playhead on a frame where the object is visible, the
user clicks **Track object**, drags a box around the object in the preview, and releases. A
background job follows the object through the clip (forwards and backwards) and stores the result
as "Object 1" in the clip's **Tracked objects** list. From that list the user can:

- **Blur** it: a `privacy-blur` (blur or mosaic) whose centre and size follow the object
  (number plates, screens, anything that is not a face);
- **follow it with an effect** of the clip that has a point (spotlight with `mask`, `fisheye`,
  `zoom-pulse`, ...): the effect's centre (and, for `privacy-blur` / `mask`, its size) follows;
- **follow it with another clip**: a title, sticker, shape or picture-in-picture on a track above
  moves with the object, keeping the offset it had from the object at the playhead.

Each of these is one undoable edit that writes ordinary keyframes.

**Non-goals.** Rotation, perspective or corner-pin tracking; scaling a follower with the object
(possible later: §13); tracking on photos, freeze frames, text, shapes, colour, compound or
adjustment clips; extending, merging or hand-editing a stored track (re-track instead); a track
box drawn during playback; following an object of a clip that is not under the follower in time;
followers updating automatically when the tracked clip is edited later; MCP tools (task 0920).

## 2. User flow

### 2.1 Track an object

1. Select one video clip (main or overlay track; its media online, its track unlocked). Put the
   playhead on a frame of that clip where the object is clear. Pause.
2. Inspector → Effects → **Tracked objects** section → **Track object**. The button turns into a
   hint "Drag a box around the object in the preview" with **Cancel**; the preview cursor becomes
   a crosshair. Esc or Cancel leaves the mode. Pressing play leaves it too.
3. Drag on the picture. The engine draws the box (white outline, dark halo, light fill) while
   dragging. The box is clamped to the source picture. Shift draws a square (in source pixels).
4. Release → if the box is at least 2 % of the picture on each side, tracking starts at once
   (`startObjectTracking`); else the mode stays armed (the box disappears) so the user can
   draw again. A plain click does nothing.
5. While the job runs the section shows "Tracking… 42 %" with **Cancel**. The user may keep
   editing and playing. One tracking job at a time (the button is disabled meanwhile).
6. End:
   - whole clip covered → toast "Object tracked"; a new row "Object 1" (numbered per media) is
     selected in the list, and its box is drawn on the paused preview;
   - part covered → the same row, toast "Object tracked from 0:01.2 to 0:04.5: it was lost
     outside that part. Followers stay where it was last seen.";
   - nothing usable → no row, toast by reason: "Not enough detail in the box: draw it around
     something with texture" (`noDetail`), "Lost the object right away: try a bigger box"
     (`lostAtStart`);
   - cancelled → nothing, no toast; error → the usual error toast.
7. Undo removes the stored object (history "Track object"); followers made from it later keep
   their keyframes (they are baked).

### 2.2 Use a tracked object

The list shows, for the selected clip, every tracked object of its media that is visible inside
the clip's used part. Clicking a row selects it (UI state): its box is drawn on the paused
preview at the playhead, so stepping through frames shows how good the track is. Row actions:

| Action | Where | Result (one history entry each) |
|---|---|---|
| **Blur** | row button, uses the Blur/Mosaic + strength of the face blur row | a new `privacy-blur` on the clip following the object (`blurTrackedObject`) |
| **Rename** | double-click the name, Enter / Esc | `renameTrackedObject`; empty restores "Object N" |
| **Delete** | row button | `removeTrackedObject` (followers keep their keys) |
| **Follow with effect** | effect row menu of the tracked clip → "Follow tracked object" → object | the effect's point (and size for blur/mask) keyed to the object (`followObject`) |
| **Follow object** | Transform section of *another* clip → "Follow" select → object → **Follow** | that clip's position keyed so it moves with the object (`followObject`) |

**Follow object (another clip).** The select lists the tracked objects of every video clip that
overlaps the follower in time on another track (label "Object 1 · clip name"). The playhead is
the anchor: where the follower is at the playhead relative to the object stays fixed. Typical use:
add a sticker over the video, drag it next to the person's head at the playhead, choose "Follow
→ Object 1". Afterwards the sticker's position lane shows the keys; moving the sticker by hand at
some frame edits that key as usual. Following again replaces the keys (re-bake, e.g. after
trimming the video or moving the sticker).

Keyboard: no new shortcut (Esc leaves the draw mode). No changes during playback: the press on
the preview while playing pauses first, as today.

## 3. Model changes (`app-core`)

### 3.1 Stored tracks (`tracking.rs`)

```rust
/// Id of a stored tracked region (UUID v7, like every id).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct TrackedRegionId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum TrackedRegionKind {
    /// Drawn by the user and followed by the region tracker.
    Object,
    /// Found by the face detector ("Find faces", optional step B6).
    Face,
}

/// A region of a media file followed over time, kept in the project so several followers can use
/// it (design `region-tracking.md` §3.1). Media time and source space, so trims, splits, speed
/// changes and every clip of the media share it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackedRegion {
    pub id: TrackedRegionId,
    pub media: MediaId,
    pub kind: TrackedRegionKind,
    /// Shown as "Object {number}" / "Face {number}" when `name` is `None`; unique per media and
    /// kind, from 1, never reused while the region exists.
    pub number: u32,
    /// The user's name, trimmed, 1..=100 chars; `None` = the default name (the UI's text).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The samples, thinned (§3.2); `RegionTrack::check` holds.
    pub track: RegionTrack,
}

// model.rs, Project:
    /// Tracked regions (F3.38, schema v15), in creation order, unique ids. Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tracked_regions: Vec<TrackedRegion>,
```

`Project::tracked_region(id) -> Option<&TrackedRegion>` and
`Project::regions_of_clip(clip) -> impl Iterator<Item = &TrackedRegion>`: the regions of the
clip's media (media clips only; not freeze, image or looping stills) whose span
`[first, last]` intersects the clip's used source range `[source_in, source_end)`.

**Invariants** (`Project::validate`, ADR-0002 §3): ids unique; `media` is a `Video` asset of the
project; `number >= 1` and unique per `(media, kind)`; `name` trimmed, 1..=100 chars when present;
`track.check()`; at most `MAX_TRACKED_REGIONS = 256` per project.

### 3.2 Pure helpers (`tracking.rs`)

```rust
impl RegionTrack {
    /// Fewer samples with the same shape: Ramer-Douglas-Peucker on centre and size (tolerances in
    /// picture fractions), first and last kept, and at least one kept sample every
    /// `MAX_SAMPLE_GAP` so `check` still holds. Linear interpolation of the result stays within
    /// the tolerances of every dropped sample.
    pub fn thinned(&self, center_tolerance: f32, size_tolerance: f32) -> RegionTrack;
}
pub const STORED_CENTER_TOLERANCE: f32 = 0.0005; // 1 px of a 1920 px picture
pub const STORED_SIZE_TOLERANCE: f32 = 0.002;
```

The RDP of `region_keyframes` (`thin`) becomes a shared private helper over a uniform index grid
(`thin(values, a, b, error_fn)`), used by both. Samples from the tracker are on a uniform grid
(misses are filled before thinning, §5.4), so the existing helper applies.

`KeyframeOptions` gains one field:

```rust
    /// Object tracks: the region counts as visible over the whole clip (outside the tracked span
    /// the values hold), so a blur stays where the object was last seen instead of switching
    /// off. Faces: `false` (phase 1 behaviour, `Hold` keys on `mix`).
    pub always_visible: bool,
```

and `KeyframeOptions::for_object(rate)` = `for_rate(rate)` with `pad = (1.1, 1.1)`,
`always_visible = true`. `region_keyframes` with `always_visible` evaluates candidates outside the
span with `RegionTrack::value_at` (which already holds the end samples) and returns
`visible = constant 1`.

### 3.3 Source → canvas placement (`placement.rs`, new; moved from `engine`)

The render graph places a media layer in `engine::render::plan::layer` with private helpers
`place`, `place_box`, `fit_size`, `sin_cos_degrees` and `visual_values`, and `Affine2`. They are
pure and depend only on `app-core` types (`Clip`, `VisualProps`, `ClipAnimations::values_at` with
an `EffectCatalog`, `MediaInfo::display_size`), so they **move to `app_core::placement`
unchanged** (step B1, a pure refactor guarded by the existing golden frames and plan snapshots).
`engine::render::plan` re-exports `Affine2` so the engine keeps compiling as is. New:

```rust
/// Where a clip's upright source picture lies on the canvas at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SourcePlacement {
    /// Unit quad of the visible (cropped) picture → canvas pixels (`LayerPlan.transform`).
    pub transform: Affine2,
    /// The crop insets at that moment (`LayerPlan.crop`).
    pub crop: CropInsets,
}

impl SourcePlacement {
    /// Canvas pixels of the source point `uv` (0..1 over the whole upright source, before crop):
    /// `transform((u - left) / (1 - left - right), (v - top) / (1 - top - bottom))`.
    pub fn canvas_point(&self, uv: Vec2) -> (f32, f32);
}

/// The placement the render graph gives `clip` at timeline time `t` (a media video/image clip or
/// a freeze frame; `t` may be in a transition handle, like `build_plan`): crop, fit into the
/// project canvas, flip, scale, rotation and position, with the clip's in/out animations from
/// `catalog`. `None` for clips without a source picture (colour, text, shape, adjustment,
/// audio) or media without a video stream.
pub fn source_placement(project: &Project, clip: &Clip, t: Time, catalog: &EffectCatalog)
    -> Option<SourcePlacement>;
```

`engine::render::plan::layer` calls `source_placement` for media and freeze clips (instead of
computing `visible`, `crop` and `place` inline), and `overlay::extras::layout_mask` calls
`SourcePlacement::canvas_point` instead of its own `canvas_of`. So the picture, the mask handles,
the region box (§6) and Follow use the same numbers.

### 3.4 Follow keyframes (`tracking/follow.rs`, new, pure)

```rust
pub struct FollowOptions {
    /// Candidate keys: one project frame.
    pub step: Time,
    /// Max deviation of the thinned keys from the dense path, canvas fractions (≈1.3 px at 1920).
    pub tolerance: f32, // 0.0007
}

/// The `position` keyframes that make `follower` move with `region` as `source` shows it.
///
/// Candidates: project frames `t` with `follower.start <= t < follower.end()` and
/// `source.start <= t < source.end()`. Object point at `t`:
/// `P(t) = source_placement(source, t).canvas_point(region.value_at(source.source_time(t)).center)`,
/// as a position `p(t) = (P.x / W - 0.5, P.y / H - 0.5)` (W, H = project canvas).
/// Anchor `a` = `at` clamped into the candidates (nearest candidate). Offset
/// `o = follower.visual.position.at(a - follower.start) - p(a)`. Keys at `t - follower.start`
/// with value `p(t) + o`, thinned with RDP to `tolerance`, `Linear` easing. Before the first and
/// after the last key the value holds (the `Animated` rule), which is also what happens where the
/// object was lost (`value_at` holds the end samples).
pub fn follow_keyframes(
    project: &Project, follower: &Clip, source: &Clip, region: &TrackedRegion, at: Time,
    catalog: &EffectCatalog, options: &FollowOptions,
) -> Result<Animated<Vec2>, FollowError>;

pub enum FollowError { NoOverlap, NotPlaced /* source has no picture */, NotVisual }
```

A single candidate gives a constant. Speed, reverse and trims of the source are handled by
`Clip::source_time`; transform keyframes and in/out animations of the source by
`source_placement` evaluated per frame. The follower's own scale, rotation, crop and animations
are untouched (the anchor offset uses its keyed position only; its animations still add on top).

**Effect follow** (same clip, source space, no placement needed): `region_keyframes(clip,
&region.track, options)` gives centre, width, height. The command writes:

| Package | Params written |
|---|---|
| `privacy-blur` | `center`, `width`, `height` (fractions of the picture, as `region_keyframes` makes them); `mix` from `visible` |
| `mask` | `center`; `width = w × aspect`, `height = h` (the mask measures in input heights, `width` the full width; `aspect` = the media's display width / height) |
| any other package with a `point` param | its first `point` param (`center` in every package today); nothing else |

Options: `for_object(rate)` for objects (pad 1.1, always visible), `for_rate(rate)` for faces; the
pad applies only where a size is written.

### 3.5 Commands (`command/tracking.rs`, new) and history

| Command | Label (key) | Does | Errors |
|---|---|---|---|
| `AddTrackedRegion { region: TrackedRegion }` (number assigned in `apply`: max of `(media, kind)` + 1) | `TrackObject` | appends to `tracked_regions` | `MediaNotFound`, `InvalidValue` (invalid track, cap) |
| `RenameTrackedRegion { id, name: Option<String> }` | `RenameTrackedObject` | sets `name` (trimmed; empty = `None`) | `InvalidValue` (unknown id, > 100 chars), `NothingToEdit` (same name) |
| `RemoveTrackedRegion { id }` (revert re-inserts at its index) | `RemoveTrackedObject` | removes it | `InvalidValue` (unknown id) |
| `AddFaceBlurs` reused: `AddFaceBlurs::new(...).with_label(BlurTrackedObject)` with one track and `KeyframeOptions::for_object` | `BlurTrackedObject` | one `privacy-blur` | as `AddFaceBlurs` (+ `InvalidValue` when the region is not of the clip's media) |
| `FollowTrackedRegion { follower, source, region, at, catalog: Arc<EffectCatalog> }` | `FollowObject` | replaces `follower.visual.position` with `follow_keyframes` | `ClipNotFound`, `TrackLocked` (follower's track), `InvalidValue` (follower = source, no visual, region not of `source`'s media, `FollowError`) |
| `AttachTrackedRegion { clip, instance, region }` | `FollowObject` | writes the params of §3.4 on the instance (replacing their keys) | `ClipNotFound`, `TrackLocked`, `InvalidValue` (unknown instance, package without a point param, region not of the clip's media, region never inside the clip) |
| `RemoveMedia` (changed) | — | also removes the media's tracked regions; revert restores them at their indices | — |

One user action = one command = one history entry (ADR-0006). The analysis is not history. Every
command validates, then swaps state, like the existing effect commands. `FollowTrackedRegion`
holds the session's catalogue (`Arc<EffectCatalog>`, installed packages do not change during a
session) because the source's in/out animations need it; tests pass an empty catalogue.

`HistoryLabel` gains `TrackObject`, `RenameTrackedObject`, `RemoveTrackedObject`,
`BlurTrackedObject`, `FollowObject`, and (optional B6) `FindFaces`.

## 4. IPC changes

### 4.1 Types (`src-tauri/src/ipc/types.rs`)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ObjectTrackingRequest {
    pub clip: ClipId,
    /// Timeline time of the frame the box was drawn on (the playhead); inside the clip.
    pub at: Time,
    /// The box in the clip's upright source picture: centre and size in 0..1 (x right, y down).
    pub center: Vec2,
    pub size: Vec2,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RegionBlurRequest {
    pub clip: ClipId,
    pub region: TrackedRegionId,
    pub mode: FaceBlurMode,
    /// `privacy-blur` `strength`, 0.005..=0.15.
    pub strength: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FollowRegionRequest {
    /// The clip that moves (title, sticker, shape, picture-in-picture).
    pub follower: ClipId,
    /// The video clip the region was tracked in, overlapping `follower` in time.
    pub source: ClipId,
    pub region: TrackedRegionId,
    /// The anchor (the playhead): the follower keeps its offset from the object there.
    pub at: Time,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AttachRegionRequest {
    pub instance: EffectInstanceRef,
    pub region: TrackedRegionId,
}

/// Why a tracking run stored nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum TrackingFailure {
    /// The box has almost no texture (grey-level spread too low to match).
    NoDetail,
    /// Lost within the first 3 frames in both directions.
    LostAtStart,
}

// JobStage gains:
    /// Object tracking: frames followed / frames of the clip's used range.
    TrackingObject,

// Views
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TrackedRegionView {
    pub id: TrackedRegionId,
    pub media: MediaId,
    pub kind: TrackedRegionKind,
    pub number: u32,
    /// `None`: the UI shows its own "Object {number}" / "Face {number}".
    pub name: Option<String>,
    /// Media-time span of the samples (flicks).
    pub start: Time,
    pub end: Time,
}
// ProjectView gains   pub tracked_regions: Vec<TrackedRegionView>,   (no samples over IPC)
// ClipView gains      pub tracked_regions: Vec<TrackedRegionId>,     (`Project::regions_of_clip`)
```

`TrackedRegionId` and `TrackedRegionKind` get `specta::Type` behind the `specta` feature like the
other model ids. Samples never cross IPC (a minute is ~2 000 samples): the UI needs only names and
spans, and the engine draws the box.

### 4.2 Commands

```rust
/// Follows the box drawn on the frame at `request.at` through `request.clip`'s used source range
/// (both directions) and stores the result as one undoable edit (`AddTrackedRegion`, history
/// `trackObject`); returns the job id at once. Progress `jobProgress` with stage
/// `trackingObject`; then `objectTrackingReport`, then `jobFinished`.
/// Immediate errors: `busy` (a tracking job runs), `invalidEdit` (unknown clip; not a video
/// media clip; `at` outside the clip; box not finite, outside 0..1 or smaller than 2 % per side),
/// `trackLocked`, `unavailable` (media offline; used range longer than 60 minutes).
/// Job errors: `cancelled`, media errors as in face blur (`unavailable` / `io`), `invalidEdit`
/// (the clip was deleted or its media changed meanwhile). A project replaced meanwhile ends
/// `cancelled`. Quit cancels it without asking.
#[tauri::command] #[specta::specta]
pub async fn start_object_tracking(state: State<'_, AppState>, request: ObjectTrackingRequest)
    -> Result<JobId, IpcError>;

/// `RenameTrackedRegion`; `name` empty or blank = the default name.
#[tauri::command] #[specta::specta]
pub fn rename_tracked_region(app: AppHandle, state: State<'_, AppState>,
    region: TrackedRegionId, name: String) -> Result<(), IpcError>;

/// `RemoveTrackedRegion`.
#[tauri::command] #[specta::specta]
pub fn remove_tracked_region(app: AppHandle, state: State<'_, AppState>,
    region: TrackedRegionId) -> Result<(), IpcError>;

/// Adds a `privacy-blur` following the region (history `blurTrackedObject`); returns its id.
/// Errors: `invalidEdit`, `trackLocked`, `unavailable` (`privacy-blur` missing or without the
/// params, as `start_face_blur`).
#[tauri::command] #[specta::specta]
pub fn blur_tracked_region(app: AppHandle, state: State<'_, AppState>,
    request: RegionBlurRequest) -> Result<EffectInstanceId, IpcError>;

/// Keys the follower's position to the region (history `followObject`).
/// Errors: `invalidEdit` (see `FollowTrackedRegion`), `trackLocked`.
#[tauri::command] #[specta::specta]
pub fn follow_tracked_region(app: AppHandle, state: State<'_, AppState>,
    request: FollowRegionRequest) -> Result<(), IpcError>;

/// Keys an effect's point (and size for `privacy-blur` / `mask`) to the region (history
/// `followObject`). Errors: `invalidEdit`, `trackLocked`.
#[tauri::command] #[specta::specta]
pub fn attach_tracked_region(app: AppHandle, state: State<'_, AppState>,
    request: AttachRegionRequest) -> Result<(), IpcError>;
```

All synchronous ones are cheap model commands on the main thread (ADR-0004): `follow_keyframes`
evaluates at most one candidate per project frame of the overlap (a 10-minute overlap at 60 fps is
36 000 placements, a few ms).

### 4.3 Event

```rust
/// A tracking run ended successfully (also with nothing stored), emitted once just before its
/// `job-finished` `Ok`. Event name `object-tracking-report`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct ObjectTrackingReport {
    pub job_id: JobId,
    pub clip: ClipId,
    /// The stored region; `None` with `failure` set.
    pub region: Option<TrackedRegionId>,
    /// Timeline span of `clip` the region covers (flicks), when stored.
    pub covered_start: Option<Time>,
    pub covered_end: Option<Time>,
    /// The object was lost before at least one end of the clip.
    pub partial: bool,
    pub failure: Option<TrackingFailure>,
}
```

### 4.4 Preview overlay and layout

```rust
// PreviewOverlay (setPreviewOverlay) gains:
    /// The tracking box to draw on a clip (task 0766). `null`: none.
    #[serde(default)]
    pub region: Option<PreviewRegionTarget>,

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PreviewRegionTarget {
    pub clip: ClipId,
    /// The box being drawn (source UV). Drawn white.
    pub draft: Option<RegionBox>,
    /// A stored region whose box at the frame is drawn (the selected row). Drawn yellow, only
    /// where the frame's media time is inside its span.
    pub tracked: Option<TrackedRegionId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RegionBox { pub center: Vec2, pub size: Vec2 }

// PreviewLayout (preview-layout event) gains:
    /// The source-UV mapping of `overlay.region.clip` when it has an exposed layer at the frame.
    pub region: Option<PreviewRegion>,

/// Source UV `(u, v)` of the clip (0..1 over the whole upright source, before crop) is at
/// `origin + u * uAxis + v * vAxis` in preview-window pixels (as `PreviewMask`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PreviewRegion {
    pub clip: ClipId,
    pub origin: PreviewPoint,
    pub u_axis: PreviewPoint,
    pub v_axis: PreviewPoint,
}
```

The draft box is sent at most once per animation frame while dragging (like guides). No new
errors; `cancelJob` cancels the tracking job.

### 4.5 MCP

Not in this task: task 0920 can add `track_object` (clip, at, box) and `follow_object` that call
the same `object_tracking::start` and commands. Recorded there.

## 5. Tracker (`crates/vision/src/region.rs`, new; pure Rust, no model)

### 5.1 Frames

- **Picture:** upright source at **long side 960** (a 1080p source gives 960 x 540), converted to
  8-bit grey (BT.601 luma of the sRGB-ish RGB `analysis_frames` returns; HDR is tone-mapped by
  the filmstrip path like faces). 960 rather than 640 because number plates and small objects
  need the detail; the pyramid keeps matching cost independent of the size (§5.2).
- **Grid:** media-time step `n x d`, where `d` is the source frame duration (exact flicks from
  `VideoInfo.frame_rate`; 1/30 s when unknown or not flick-exact) and
  `n = max(1, floor((1/30 s x |speed|) / d))` with the clip's constant speed. So a 30 fps source
  is tracked frame by frame, a 60 fps one every second frame, a 120 fps slow-motion clip at 0.25x
  every frame (30 per timeline second). Template matching needs small motion between frames; the
  face grid (1/15 s) halves the steps a moving object can make and the search window would have
  to double.
- **Range:** the clip's used source range `[source_in, source_end)` widened by one step at both
  ends (as faces). Start frame: the grid point at or before `clip.frame_sample_time(at)`.
- **Forward:** one `analysis_frames` call from the start frame to the range end.
- **Backward:** new `engine::media::analysis::analysis_frames_backward(path, asset, range, grid,
  long_side, chunk = 2 s, cancel, visit)`: for chunks `[end - 2 s, end)`, `[end - 4 s, end - 2 s)`,
  ... it calls `analysis_frames` on the chunk, keeps the pictures (the caller's `visit` converts to
  grey first: about 520 KB per frame, 60 frames = 31 MB at 30 fps), then visits them newest first.
  Decoding costs up to 2x forward because each chunk seeks to a keyframe; fine for clips of
  seconds to a few minutes.
- Frame decoding stays in `engine`, the tracker gets plain grey buffers, as ADR-0013 §4.

### 5.2 Algorithm

```rust
pub struct GreyImage { pub width: u32, pub height: u32, pub data: Vec<u8> }
impl GreyImage { pub fn from_rgb(rgb: &[u8], width: u32, height: u32) -> Result<Self, VisionError>; }

/// A box in picture fractions (the `RegionSample` convention).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Region { pub center: Vec2, pub size: Vec2 }

pub struct RegionTrackerOptions { // defaults
    pub template_max: u32,     // 32: template long side (px) at the coarse level
    pub search: f32,           // 1.0: coarse search radius in template sizes
    pub lost_score: f32,       // 0.55: NCC below this is a miss
    pub anchor_score: f32,     // 0.35: NCC of the first template below this is a miss (drift guard)
    pub update_score: f32,     // 0.8: NCC above this blends the patch into the template
    pub update_rate: f32,      // 0.15
    pub max_misses: u32,       // frames bridged at 30 per second: 15 (0.5 s)
    pub scale_step: f32,       // 0.04: scales tried: 1 - s, 1, 1 + s
    pub min_side_px: u32,      // 12: box side at level 0
    pub min_spread: f32,       // 6.0: grey standard deviation of the first template
}

pub enum StartError { TooSmall, NoDetail }
pub enum Step { Found { region: Region, score: f32 }, Missed, Lost }

pub struct RegionTracker { /* level, templates per level, first template, velocity, misses */ }
impl RegionTracker {
    pub fn new(frame: &GreyImage, region: Region, options: RegionTrackerOptions)
        -> Result<Self, StartError>;
    /// The region in the next frame of the run (either time direction; one tracker per direction).
    pub fn step(&mut self, frame: &GreyImage) -> Step;
}
```

> Steps 1, 3, 4 and 5 were changed by task 0776; see §5.5 for what differs.

1. **Start.** Level `L` = the smallest level with `box long side / 2^L <= template_max` (at most
   4). Templates are cut from the start frame's pyramid at levels `L` and `max(0, L-2)..L` (the
   refinement levels, §3 below), at the box size. The first (anchor) template is kept forever.
   `TooSmall` if a side is under `min_side_px`; `NoDetail` if the grey standard deviation of the
   level-0 box is under `min_spread`.
2. **Predict.** Centre = last centre + velocity (mean displacement of the last 3 found frames;
   halved for every missed frame).
3. **Coarse search.** At level `L`, zero-mean normalised cross-correlation of the current template
   at every integer position within `search x template size` (times `1 + 0.5 x misses`, at most 3)
   of the prediction. Window sums and squared sums come from integral images of the search
   window, so a position costs one dot product. Template ≤ 32 x 32, window ≤ 96 x 96:
   ≈ 9 M multiply-adds, ~1-3 ms scalar (plain loops LLVM vectorises; no SIMD crate).
4. **Refine.** Down the pyramid to level `max(0, L-2)`: ±2 px around the doubled position. At the
   finest level also try the template scaled by `1 ± scale_step` (bilinear, about its centre);
   a scale wins only if its score beats scale 1 by more than 0.01. Sub-pixel position from a
   parabola fit over the 3 x 3 scores.
5. **Decide.** Score = NCC at the finest level. A miss if score < `lost_score`, or the anchor
   template (at the current scale) scores < `anchor_score` at the found spot (the adaptive
   template has drifted onto background), or more than half the box is outside the picture.
   A miss emits no sample; `max_misses` misses in a row → `Lost` (also at once when more than
   half the box is outside the picture: the object left the frame). Else `Found`: emit the box,
   update velocity, reset misses, and if score ≥ `update_score` blend the patch into the
   templates of all levels: `t = (1 - rate) t + rate patch`.

### 5.3 Run and result

```rust
/// Merges the backward run (newest first), the start box and the forward run into one track on
/// the uniform grid: misses inside the run are filled by linear interpolation (they are at most
/// `max_misses` long, < MAX_SAMPLE_GAP), centres smoothed with a centred 3-sample mean, sizes
/// with a 9-sample mean (scale search jitter), then thinned with `RegionTrack::thinned`.
pub fn finish_region_track(start: (Time, Region), backward: &[(Time, Region)],
    forward: &[(Time, Region)]) -> RegionTrack;
```

- Each direction stops at `Lost`, at the range end, or on cancel. A direction that stopped
  early counts its remaining frames as done for the progress bar.
- `LostAtStart` if fewer than 3 frames were found in total besides the start frame (and the clip
  has more than 3 frames in range).
- Partial = a direction stopped by `Lost` before its range end.
- No cache: the result depends on the drawn box; cancel stores nothing.

### 5.4 Budget

| Case | Budget | Measured by |
|---|---|---|
| `RegionTracker::step`, 960 x 540, box 200 x 200 and 40 x 15 | ≤ 3 ms each, release | `cargo test -p vision --release -- --ignored region_timing` |
| Tracking `phone-1080p-h264-sdr-30s.mp4`, box from the middle (both ways) | ≤ 20 s | `info` log line `object tracked` (frames, found, misses, decode ms, track ms, partial) |
| Tracking `phone-android-4k60-hevc-30s.mp4` (every second frame) | ≤ 60 s (decode bound) | same |
| UI while tracking | responsive; job thread below normal, tracker single-threaded | manual |

### 5.5 Objects that come closer (amendment 2026-12-25, task 0776)

An object that starts far away and drives up to the camera was lost or only partly covered:

- the parabola limited the scale to half a step, 2 % per frame, while an object near the camera
  grows faster than that, and a small box had no scale at all (a 4 % step rounded to the same
  number of pixels);
- the levels and templates were fixed by the first box, so a grown box was compared with a few
  enlarged pixels, and a step cost up to a second because the match ran at nearly full size;
- a box partly outside the picture could not be matched where it was;
- while the object was hidden, a weak match far away was accepted, and its jump became the
  velocity that carried the prediction out of the picture (`Lost` at once).

What changed (same public API and stored data):

- **Levels follow the box.** `L` is chosen again (at most 5) and the templates are resampled when
  the box differs from them by more than 15 %; the detail a closer object shows comes in through
  the template update.
- **Scale.** The size is predicted from the smoothed growth rate. Around it five sizes,
  `exp(k * scale_step)` for `k` in `-2..=2`, are resampled from the picture to the template's size
  (no rounding to pixels); score = template NCC + 0.5 x anchor NCC, so the size does not creep with
  the adaptive template. A parabola gives the size between the steps.
- **Anchor** (at most 64 px long, with its halves): compared at its own resolution, not enlarged.
- **Picture edge.** Only the part of the box inside the picture is matched, less 10 % of the side
  so the object can still move outwards. A box mostly outside is `Lost` only if it also covers less
  than half the picture. `region_keyframes` cuts a box larger than the picture to its visible part.
- **Far matches** need a higher score: `lost_score` at the prediction, rising to `update_score` one
  box away.

Known limit: an object with little contrast to its background in a heavily compressed picture still
gets too small a box (66-73 % of its size after a 9x approach in the generated clips) or is lost.

Not changed: after a real loss the blur stays at the last box (`always_visible`), so an object that
is hidden for more than 0.5 s and comes back elsewhere is uncovered. The report says where tracking
stopped.

## 6. Engine and preview impact

- **Placement:** §3.3 (moved to `app-core`; `layer()` and `layout_mask` call it). No visual change:
  existing goldens and `insta` plan snapshots must stay byte-identical.
- **Overlay (`render/overlay.rs`, `overlay/extras.rs`):** `PreviewOverlay.region:
  Option<RegionTarget>`; `layout()` fills `PreviewLayout.region` (origin, u, v of the target clip's
  exposed layer, from `source_placement` + `to_window`) whether or not the clip has handles;
  `tessellate` draws, after the handles: the draft box (1 px white outline on a dark halo, white
  fill at 15 % alpha) and the tracked box (1.5 px yellow `#FFD400` outline on a halo), both as
  quads through the UV mapping (so a rotated or flipped layer shows a rotated box). The tracked
  box is evaluated from the snapshot: `project.tracked_region(id)` → `value_at(source_time)` of
  the clip at the plan time, drawn only inside its span. Paused only, like the other handles.
- **No render-graph, shader, decode-cache, audio or export change.** Followers are ordinary
  keyframes, so preview and export agree by construction.

## 7. UI impact

New `ui/src/features/tracking/`:

- `objectTracking.ts` (store + sync, modelled on `faceBlur.ts`): `drawing: { clip } | null`,
  `draft: RegionBox | null`, `job: { jobId, clip, progress } | null`, `selected: TrackedRegionId |
  null`; `armTracking(clip)`, `disarmTracking()`, `startTracking(clip, at, box)`,
  `cancelTracking()`; listeners for `jobProgress` (stage `trackingObject`),
  `objectTrackingReport` (toasts, select the new row) and `jobFinished`. Disarm on play, on
  selection change away from the clip, on Esc.
- `regionDraw.ts` (pure): `boxFromDrag(region: PreviewRegion, p0, p1, square)` → `RegionBox` in
  UV via `uvAt` from `features/compositing/mask.ts` (clamped to 0..1; Shift = square in source
  pixels using the media's display aspect); `isBigEnough(box)` (≥ 0.02 per side).
- `followCandidates.ts` (pure): for a follower clip, the `(sourceClip, region)` pairs from clips
  on other video tracks overlapping it in time whose `trackedRegions` are non-empty; label data.
- `regionName.ts`: `regionLabel(view)` = name or "Object {n}" / "Face {n}".

Changed:

- `features/preview/pointer.ts`: an armed **region** mode next to the eyedropper
  (`deps.regionDraw?: () => { clip } | null`): crosshair cursor (mirrored to the native cursor
  by `nativeInput.ts` as today), press → drag past `DRAG_THRESHOLD` updates the draft (once per
  frame) → release calls `startTracking` when big enough; no selection change, no move gesture;
  Esc disarms; press while playing pauses only.
- `features/preview/overlaySync.ts`: `region` target in `setPreviewOverlay` (the drawing clip with
  the draft, or the selected row's clip with `tracked`); resend on draft/selection change.
- `features/preview/previewStore.ts`: keeps `layout.region`.
- `features/inspector/EffectsSection`: new `TrackedObjectsSection.tsx` under `FaceBlurRow` for one
  selected video media clip: the button / hint / progress, and the rows.
- Effect rows (`features/effects/*` row menu): "Follow tracked object ▸ {objects}" for instances
  with a `point` param on a clip with `trackedRegions`.
- Transform section (`features/inspector/...`): `FollowRow.tsx` ("Follow" select + button) for a
  single selected visual clip that has candidates.
- History labels and i18n (below). Nothing is drawn over the preview by the DOM.

### 7.1 Test ids

`tracked-objects-section`, `track-object-button`, `track-object-hint`, `track-object-cancel-draw`,
`track-object-progress`, `track-object-cancel`, `tracked-object-row-{id}`, `tracked-object-name`,
`tracked-object-blur`, `tracked-object-delete`, `effect-follow-object` (menu item),
`effect-follow-object-{regionId}`, `follow-object-select`, `follow-object-apply`; optional B6:
`tracked-objects-find-faces`.

### 7.2 Strings (en / pl)

| Key | English | Polish |
|---|---|---|
| section title | Tracked objects | Śledzone obiekty |
| button | Track object | Śledź obiekt |
| hint | Drag a box around the object in the preview | Zaznacz obiekt prostokątem w podglądzie |
| cancel draw | Cancel | Anuluj |
| progress | Tracking… {p} % | Śledzenie… {p} % |
| default names | Object {n} / Face {n} | Obiekt {n} / Twarz {n} |
| blur | Blur | Rozmyj |
| delete | Delete | Usuń |
| rename hint | Double-click to rename | Kliknij dwukrotnie, aby zmienić nazwę |
| empty list | No tracked objects in this clip yet | Brak śledzonych obiektów w tym klipie |
| toast done | Object tracked | Obiekt śledzony |
| toast partial | Object tracked from {from} to {to}: it was lost outside that part. Followers stay where it was last seen. | Obiekt śledzony od {from} do {to}: poza tym fragmentem został zgubiony. Elementy podążające zostają tam, gdzie był widziany ostatnio. |
| failure noDetail | Not enough detail in the box: draw it around something with texture | Za mało szczegółów w zaznaczeniu: zaznacz coś z wyraźną fakturą |
| failure lostAtStart | Lost the object right away: try a bigger box | Obiekt zgubiony od razu: spróbuj większego zaznaczenia |
| disabled: playhead | Move the playhead over this clip first | Najpierw ustaw głowicę na tym klipie |
| disabled: busy | Another object is being tracked | Trwa śledzenie innego obiektu |
| disabled: locked / offline | (reuse the face blur texts) | (jak przy rozmyciu twarzy) |
| effect menu | Follow tracked object | Podążaj za obiektem |
| follow row label | Follow | Podążaj za |
| follow button | Follow | Podążaj |
| follow hint | Keeps its offset from the object at the playhead | Zachowuje odległość od obiektu z miejsca głowicy |
| history | Track object · Rename tracked object · Delete tracked object · Blur tracked object · Follow object | Śledzenie obiektu · Zmiana nazwy obiektu · Usunięcie śledzonego obiektu · Rozmycie obiektu · Podążanie za obiektem |
| B6 (optional) | Find faces · Faces found: {n} | Znajdź twarze · Znalezione twarze: {n} |

## 8. Project file

`schemaVersion` 14 → **15**: `Project.trackedRegions` (omitted when empty). Migration step
`tracked_regions_step(value, 15)` only sets the version (the field defaults to empty); the bump
exists so an older app refuses a file with tracked regions (`TooNew`) instead of dropping them on
save (ADR-0002 §2, §4, like v14). New fixture `crates/app-core/tests/fixtures/project-v15.json`
with one video clip, one tracked object (a few samples) and a text clip with baked follow keys;
the v14 fixture loads and migrates; a serialization round-trip and the canonical snapshot test
are updated. Size: thinned samples are 4-6 per second for a walking subject, about 30 KB per
tracked minute.

## 9. Performance budget

§5.4 for analysis. Commands: `FollowTrackedRegion` on a 60 s overlap at 30 fps ≤ 5 ms
(`cargo test -p app-core --release -- --ignored follow_timing`). Playback: unchanged (followers
are keyframes; a tracked blur costs what a `privacy-blur` costs). `ProjectState` grows by about
100 bytes per region (no samples).

## 10. Test plan

**`app-core` (`cargo test -p app-core`)**
- `placement`: unit tests moved with the code; proptest: for random fit/crop/scale/rotation/flip/
  position, `canvas_point` of the source centre without crop is `(W (0.5 + pos.x), H (0.5 +
  pos.y))`; the four corners of the visible crop equal `transform` of the unit corners; distances
  scale with `|scale|`.
- `RegionTrack::thinned`: dense linear → 2 samples; RDP bound holds for random tracks (proptest);
  `check` holds (gap rule); idempotent.
- `region_keyframes` with `always_visible`: constant `mix`, values hold outside the span.
- `follow_keyframes`: identity placement → follower path = object path + offset; anchor keeps the
  follower's position exactly; source scaled 2x / rotated 90° / flipped / cropped / speed 2x /
  reversed / moved on the timeline → expected canvas paths; overlap only partly → keys only in the
  overlap; proptest: every candidate within `tolerance` of the dense value, key times in
  `0..=follower.duration`, sorted, unique.
- Commands: each applies, undoes to an identical project, redoes with the same ids; one history
  entry with the right label; locked track, wrong media, unknown ids, follower = source → errors
  with the project unchanged; `RemoveMedia` removes and restores regions; number assignment;
  `Project::validate` rejects each broken invariant.
- Serialization: v14 → v15 migration, `project-v15.json` round trip, snapshot.

**`vision` (`cargo test -p vision`)**
- Synthetic (pure, seeded noise textures): translation 4 px/frame and a circle path → mean error
  ≤ 0.5 px, max ≤ 1.5 px at level 0; scale 1 %/frame over 30 frames → size within 5 %; brightness
  ramp ±20 % → still found; 5-frame occlusion by flat grey → bridged; disappearance → `Lost` after
  `max_misses`; leaves the picture → `Lost`; flat box → `NoDetail`; tiny box → `TooSmall`;
  deterministic (same input, same output).
- `finish_region_track`: merge order, interpolation of misses, smoothing, thinned output passes
  `check`.
- Real fixture: `crates/engine/tests/fixtures/media/face-pan-2s.mkv` decoded through `engine`
  (dev-dependency): a box on the head at 1.0 s, tracked both ways → covers 0-2 s; centre x follows
  the known linear pan (10 → 220 px of 320 over 2 s, head 90 px wide) within 3 px.
- Ignored timing test (§5.4).

**`engine`**
- `analysis_frames_backward`: visits the same grid indices as forward, in reverse; chunk borders
  have no gap or duplicate; cancel stops.
- `source_placement` parity: for the plan snapshots' projects, `layer.transform` / `crop` equal
  `source_placement`; existing goldens unchanged (the refactor guard).
- Overlay (pure, no GPU): `layout` fills `region` for an exposed layer (also without handles) and
  not for a hidden one; `tessellate` emits the draft and tracked quads at the expected window
  corners for a rotated, flipped, cropped layer; tracked box absent outside the span.

**`src-tauri`**
- Job on `face-pan-2s.mkv` (real decoder, real tracker): progress counts, region stored with the
  expected span, report `partial: false`, one history entry; cancel → nothing stored; project
  replaced → cancelled; clip deleted → `invalidEdit`; flat box → report `noDetail`, nothing stored;
  `busy` on a second start; checks of `start_object_tracking`.
- Commands: request validation and error kinds; `ProjectView.trackedRegions` and
  `ClipView.trackedRegions` contents; overlay type conversion.

**UI (Vitest)**
- `regionDraw`: UV from window points through a rotated/flipped mapping, clamping, square with
  Shift, minimum size.
- `pointer.ts`: armed region mode — drag draws (draft updates throttled), release starts tracking,
  small box keeps the mode, Esc disarms, no selection change, press while playing pauses.
- `TrackedObjectsSection`: visibility (single video media clip), disabled reasons, progress and
  cancel for the running clip only, report → toasts (done, partial with formatted times, each
  failure), row rename/blur/delete calls.
- `followCandidates`, `FollowRow`, effect-row menu item visibility and calls.
- i18n: every new key has en and pl.

**End-to-end (`pnpm e2e`; on this PC run with `CUTFRAME_E2E_CDP_PORT=9333`)**
- `e2e/specs/18-object-tracking.spec.ts`, committed fixture: import `face-pan-2s.mkv`, append it,
  add a text title over it (overlapping), select the video, playhead at 1.0 s, **Track object**,
  drag a box around the head on the preview with CDP mouse events (as `16-chroma-key-pick`), wait
  for the report and the row; select the title, Follow → Object 1 → the title's position keys
  move right with the pan (the 320 x 180 fixture fills the 16:9 canvas and the head moves 210 of
  320 px, so `x` of the last key minus the first is about 0.66; assert > 0.4); undo removes the
  keys; then **Blur** on the row adds a
  `privacy-blur` with keyed centre; undo; delete the row.
- Real footage (skips without `CUTFRAME_TEST_MEDIA`): `faces\315-720.mp4` (people walking), a box
  on one walker at a fixed time from the spec, track, then check the report covers at least 70 %
  of the clip and the stored span is non-trivial; timeout 300 s.

**Manual (Done-when of 0770's F3.38 line)** in `pnpm dev` and an exported file: a title follows a
walking person across a 10-second real clip without manual fixes; a number plate on the owner's
footage stays blurred. Recorded in the catalogue note.

## 11. Task breakdown (ordered; each step one reviewable commit; `pnpm check` before each)

**backend**
- **B1 Placement move (refactor).** `app_core::placement` (`Affine2`, `place`, `place_box`,
  `fit_size`, `sin_cos_degrees`, `visual_values`, `SourcePlacement`, `source_placement`);
  `engine::render::plan::layer` and `overlay::extras::layout_mask` use it; re-export `Affine2`.
  Goldens and snapshots unchanged; placement proptests.
- **B2 Model.** `TrackedRegion*` types, `Project.tracked_regions`, `regions_of_clip`, validation,
  schema v15 + migration + `project-v15.json`, `RegionTrack::thinned` (shared RDP),
  `KeyframeOptions::always_visible` + `for_object`, `RemoveMedia` change.
- **B3 Commands.** `AddTrackedRegion`, `RenameTrackedRegion`, `RemoveTrackedRegion`,
  `AddFaceBlurs::with_label`, `follow_keyframes`, `FollowTrackedRegion`, `AttachTrackedRegion`,
  history labels; tests of §10.
- **B4 Tracker.** `vision::region` (`GreyImage`, `RegionTracker`, `finish_region_track`) with
  synthetic, fixture and timing tests. `engine::media::analysis::analysis_frames_backward`.
- **B5 Shell.** `src-tauri/src/object_tracking.rs` (slot, job: decode both ways, track, apply
  through `edit_when_idle`, report; quit cancels), `start_object_tracking`, the five sync
  commands, `JobStage::TrackingObject`, `ObjectTrackingReport`, views, overlay types + engine
  overlay (layout `region`, tessellation, tracked-box evaluation); `pnpm bindings`; tell
  `frontend` the exact contract (§4). Then update `docs/architecture/` (`02-domain-model.md`:
  tracked regions, placement module; `04-persistence-and-lifecycle.md`: v15; `05-ipc-contract.md`:
  commands, event, stage, overlay/layout fields; `06-media-pipeline.md`: backward analysis;
  `07-preview-and-render.md`: placement in `app-core`, region overlay).
- **B6 (optional, cut first) Find faces.** `start_face_tracking(clip) -> JobId` reusing
  `face_blur::run` up to the capped tracks, then one `AddTrackedRegions` (kind `face`, history
  `findFaces`); `FaceBlurReport` gains `regions: Vec<TrackedRegionId>` (empty for blur runs).

**frontend** (after B5; B6 parts after B6)
- **F1** `features/tracking/` store/sync, `regionDraw.ts`, `pointer.ts` region mode,
  `overlaySync.ts` region target, Vitest.
- **F2** `TrackedObjectsSection` (button, hint, progress, rows: select/show, rename, blur,
  delete), toasts, history labels, i18n en + pl, Vitest.
- **F3** Follow: `followCandidates.ts`, `FollowRow` in the Transform section, effect-row menu
  item, Vitest.
- **F4** e2e `18-object-tracking.spec.ts` (committed fixture + gated real clip), run with
  `CUTFRAME_E2E_CDP_PORT=9333 pnpm e2e`.
- **F5 (optional, with B6)** "Find faces" button and report toast.

**orchestrator / owner**
- Manual real-footage check (§10), catalogue: F3.38 → done/partial with evidence, F3.39 note
  (plates / any region), F2.42 note; version bump per the task workflow.

**Cut list (in this order if scope must shrink):** B6/F5 Find faces; the tracked box drawn for the
selected row (keep only the draft box); `mask` size mapping (centre only); backward tracking
(forward only from the playhead; the hint then says "put the playhead where the object first
appears").

## 12. Diagrams

```mermaid
sequenceDiagram
  actor U as User
  participant UI as Inspector + pointer.ts
  participant Eng as Engine overlay
  participant IPC as start_object_tracking
  participant Job as tracking job (below normal)
  participant A as engine analysis_frames (fwd / backward chunks)
  participant V as vision RegionTracker
  participant Doc as Document (main thread)
  U->>UI: Track object
  UI->>Eng: setPreviewOverlay(region: {clip})
  Eng-->>UI: preview-layout (region: origin, uAxis, vAxis)
  U->>UI: drag on the picture
  UI->>Eng: setPreviewOverlay(region.draft) per frame
  U->>UI: release
  UI->>IPC: startObjectTracking(clip, at, box)
  IPC-->>UI: JobId
  IPC->>Job: start_dedicated(snapshot)
  Job->>A: forward from the start frame
  loop each frame
    A-->>Job: RGB → grey
    Job->>V: step(frame)
    Job-->>UI: job-progress (trackingObject)
  end
  Job->>A: backward in 2 s chunks
  loop each frame, newest first
    Job->>V: step(frame)
  end
  Job->>V: finish_region_track (fill, smooth, thin)
  Job->>Doc: edit_when_idle: AddTrackedRegion
  Doc-->>UI: project-changed (trackedRegions)
  Job-->>UI: object-tracking-report
  Job-->>UI: job-finished Ok
  U->>UI: select a title → Follow → Object 1
  UI->>Doc: followTrackedRegion(follower, source, region, at)
  Doc->>Doc: follow_keyframes (source_placement per frame)
  Doc-->>UI: project-changed (position keys)
```

```mermaid
stateDiagram-v2
  [*] --> Idle
  Idle --> Drawing: Track object
  Drawing --> Idle: Esc / Cancel / play / selection change
  Drawing --> Drawing: release with a box < 2 %
  Drawing --> Running: release with a valid box
  Running --> Idle: report + jobFinished Ok (row selected, toast)
  Running --> Idle: Cancel / jobFinished cancelled
  Running --> Idle: jobFinished error (toast)
  Idle --> Disabled: locked, offline, playhead off the clip, another tracking job
  Disabled --> Idle: condition cleared
```

## 13. Risks and later

- **Tracker quality on real footage** (motion blur, occlusion by passers-by, low texture):
  bridged up to 0.5 s, then stops and reports the covered part; re-tracking from another frame
  gives a second object. If the owner's footage shows frequent loss, the first upgrade is a
  re-acquire search over the whole picture with the anchor template after a loss (cheap, local to
  `vision`).
- **Drift onto background** with the adaptive template: the anchor check limits it; tests with a
  textured background moving differently pin it.
- **Placement move** touches the render graph: the refactor step lands alone with byte-identical
  goldens and snapshots.
- **Baked followers go stale** after the tracked clip is moved, trimmed or retimed, or the follower
  is moved in time: documented in the follow hint; Follow again re-bakes in one click.
- **Schema v15**: an older app refuses projects with tracked regions (intended).
- **Later (not designed):** follower scale with the object (`scale(t) = scale(a) x size(t) /
  size(a)`); rotation estimation; extending a track from its lost point; MCP tools (0920).

## 14. Choosing which faces to blur (task 0775, added 2026-12-25)

Steps B6 and F5 of §11, extended: the user blurs some faces and leaves the others sharp.

| Question | Decision | Why |
|---|---|---|
| Where do found faces live? | Stored `TrackedRegion`s of kind `face`, one undo step `findFaces` | the type, names, rename and delete exist; a found face survives a restart |
| How does the user tell faces apart? | A picture and a number per row, the same number on a box over the paused preview; box and row both tick | names like "Face 7" alone do not say who it is |
| What is ticked at first? | Nothing | the user came to pick a few; "All" is one click |
| Is the choice saved? | No, UI state only | the blurs are the result; a saved choice would be a second truth |
| How many faces? | 64 per run, 256 regions per project; 8 per "Blur selected" | crowds must be listable; the blur cap is the render cost of 0765, and a second click blurs more |
| Running "Find faces" again | Matched by box overlap: no duplicates, names and numbers kept, longer tracks grow | trimming a clip out and searching again is normal |
| Two faces that meet | Both tracks are cut there (`split_meetings`) and the UI says one person may have several rows | linking by position can swap two people, which would blur the wrong one and expose the chosen one; a cut can only ask for one more tick |
| Whose blur is it? | `EffectInstance.region`, optional, a label only | the effect row reads "Face 2 · Region blur"; schema 22 was not released yet, so no bump |
| Blurring a face again | Its blur in that clip is rewritten | two blurs on one face cost twice and hide edits |
| "Blur all faces" | Unchanged from 0765, cap 8, tracks not cut | everyone is blurred, so a swap does not matter |

Limits: a person who leaves the picture for longer than the tracker bridges comes back as a new face
(telling that it is the same person needs a face embedding model and its own ADR), so the list asks
the user to watch the whole clip before export. Boxes are drawn on the paused preview only.
