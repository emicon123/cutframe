# Design: scene cuts, stabilisation and auto reframe

- **Status:** Proposed (task 0770)
- **Date:** 2026-12-25
- **Features:** F3.34 stabilisation, F3.40 auto reframe, F3.41 scene cuts. F3.38 and F3.39 are done
  (`region-tracking.md`, `face-tracking.md`).
- **Builds on:** `face-tracking.md` §5 (analysis pictures, faces, cache), `region-tracking.md` §3
  (`placement`, thinning), `beats.md` §5 (a batch of splits), `render-graph.md` §4 (layer pass),
  `compound-group-speed-curves.md` §4.8 (jobs in an open compound).
- **Decision records:** ADR-0013 (0770 uses classical CV: own code in `crates/vision`, no model, no dependency);
  ADR-0002 amendment 2026-12-25 (motion paths are stored in the project).

## 1. Decisions

| Topic | Decision | Rejected (why) |
|---|---|---|
| Scene cuts | Hard cuts only, found on every source frame, applied as splits; nothing stored | Dissolves and fades (many false hits on fast motion); cut markers to review first (undo does the same) |
| Motion model | One similarity per source frame: shift, rotation, scale | Homography, mesh warp, rolling-shutter correction (wobble when they go wrong) |
| Where the path lives | In the project, per media, in media time | The preview cache: the picture would depend on a file that another PC, the export or the render cache may not have |
| Key of a sample | **The timestamp of its source frame** | A fixed step `floor(t / step)`: phone video has a variable frame rate and a track can start between grid points. One frame with its neighbour's correction is a visible jolt |
| Several paths per media | Each run stores its clip's range; paths inside the new one go | One path over the union: two short clips from both ends of a 2 h file would analyse 2 h |
| Smoothing | At plan time, from the path and the level | Baked keyframes (thousands per clip, and they would fight the user's own); a baked smooth path (one more thing to keep in step) |
| Zoom | One constant per clip | Changing zoom (breathing picture, and textures of a new size in every frame) |
| Where it is applied | When the layer samples its source, after the clip effects | Before the effects: tracked blurs would come off their object |
| Reframe | Ordinary `position` keys on a `fill` clip | A live link to the subject (`region-tracking.md`, Decisions); a generated crop (fights the crop tool) |
| Subject | A tracked object the user picks, else the largest face of each scene | Saliency models (a model and an ADR); switching between faces inside a scene (nervous camera) |

**Non-goals:** dissolves, rolling shutter, a stabilisation strength slider, stabilising compounds and photos,
zooming the reframe in or out, two subjects in one frame, following a later change of the canvas ratio
(run it again), MCP tools (task 0920).

## 2. User flow

Inspector section **Framing** for video clips, with three rows; the clip menu has *Split at scene cuts* and
*Auto reframe*.

1. **Stabilise** (one clip): *Off / Light / Medium / Strong*. The first choice analyses the clip (progress,
   *Cancel*); later choices are instant. The row shows the zoom it costs ("Zoom 108 %"). After the clip was
   extended past the analysed part it says so and offers *Analyse again*.
2. **Auto reframe** (one or more clips): set the project's ratio first, as today. *Follow*: "Automatic
   (faces)" or, with one clip, one of its tracked objects. The toast counts the reframed clips, those without
   a face (centred) and those that already have the ratio.
3. **Split at scene cuts** (one clip): the toast says how many cuts, or that there are none.

Each result is one undo step: `stabilizeClip`, `removeStabilization`, `autoReframe`, `splitAtSceneCuts`.
Editing and playback go on during a job. No new shortcuts.

## 3. Model (`app-core`)

```rust
// motion.rs
/// The camera's motion through a part of a video. Shifts are in picture heights.
pub struct MotionPath {
    pub media: MediaId,
    pub start: Time,                   // analysed media-time range, half-open
    pub end: Time,
    pub samples: Arc<MotionSamples>,   // one per source frame
}
pub struct MotionStep { pub dx: f32, pub dy: f32, pub angle: f32, pub ln_scale: f32 }   // from the previous frame
pub struct MotionSample { pub time: Time, pub dx: f64, pub dy: f64, pub angle: f64, pub ln_scale: f64 } // sums since `start`
impl MotionSamples {
    pub fn from_steps(frames: &[(Time, MotionStep)]) -> Self;            // quantises, §4
    pub fn shown_at(&self, t: Time) -> usize;                            // last sample with time <= t
}

pub enum StabilizeLevel { Light, Medium, Strong }                        // IPC
pub struct Stabilize { pub level: StabilizeLevel, pub zoom: f32 }        // IPC, in VisualProps
pub struct StabilizeMap { pub to_source: Affine2, pub zoom: f32 }        // placement.rs

/// The map for `clip` when it shows media time `t`; `None` when the clip is not stabilised.
pub fn stabilize_map(project: &Project, clip: &Clip, t: Time) -> Option<StabilizeMap>;
/// The zoom that hides the borders over the clip's used range, at most the level's cap.
pub fn zoom_for(path: &MotionPath, used: Range<Time>, level: StabilizeLevel, aspect: f64) -> f32;

// model.rs, props.rs
Project.motion_paths: Vec<MotionPath>          // omitted when empty
VisualProps.stabilize: Option<Stabilize>       // omitted when none
Project::motion_path(&self, clip: &Clip) -> Option<&MotionPath>   // covers the used range, else the largest overlap
```

`SourcePlacement` gets `stabilize: Option<StabilizeMap>`; `canvas_point` maps a source point through the
inverse of `to_source` before the crop. So Follow, the region box, the mask handles and the reframe use the
picture as it is drawn. `source_placement` looks the map up at the clip's *sample time* of the frame
(`handle_sample_time`), as the render plan does.

| Command | Label | Does |
|---|---|---|
| `split_at_scene_cuts(project, clip, cuts: &[Time])` → `(Batch, u32)` | `SplitAtSceneCuts` | `SplitClips`, last cut first; linked sound splits along |
| `StabilizeClip { clip, level, path: Option<MotionPath> }` | `StabilizeClip` | stores the path (removing those of the same media inside it), computes the zoom, sets `stabilize`; revert restores all three |
| `RemoveStabilization { clip }` | `RemoveStabilization` | clears `stabilize`; the path stays, so turning it on again is instant |
| `AutoReframe { clips: Vec<(ClipId, Reframe)> }` | `AutoReframe` | sets `fit`, `scale`, `position` (§7) |
| `RemoveMedia` (changed) | | takes the media's paths along; revert restores them |

- **Validation:** a path names a video asset; `0 <= start < end`; sample times rise strictly inside the range
  and the first is `start`; at most `MAX_MOTION_SAMPLES` = 54 000 per path and 256 paths. `stabilize` is allowed
  on video media clips and freeze frames; `zoom` in `1.0..=1.30`. A stabilised clip without a path is
  valid: it is zoomed and not moved.
- **Copies:** split, duplicate and freeze frame keep `stabilize`, so a freeze shows the picture it froze.
  Pasting *attributes* keeps the target's own value (as with the noise profile): it belongs to the footage.
- `Project::opened_at` copies the list like `tracked_regions`; the samples are shared through the `Arc`.

## 4. Project file

Schema 23; the migration only raises the number (both fields have defaults), plus the fixture
`project-v23.json` with one path.

`"samples"` is base64 (the workspace's `base64`, new for `app-core`) of 12 little-endian bytes per
frame: `u32` flicks since the previous frame, then four `i16` steps (dx, dy, angle in radians, ln scale) in
units of 2^-16. The rounding error is carried into the next step, so it never adds up. A step beyond ±0.5
counts as unreliable. A frame shown longer than 5 s is repeated as a still sample, so the `u32` is
always enough. **Size:** 16 characters a frame, 29 KB per minute at 30 fps, 864 KB for the longest path.

Samples never cross IPC. Paths of clips that are gone stay until their media is removed.

## 5. Analysis

### 5.1 Every source frame (`engine::media::analysis`)

`analysis_frames` hands out the picture of a grid point without its timestamp, repeats and skips frames.
Cuts and motion need each frame once and its real time:

```rust
pub struct SourceFrame<'a> {
    pub time: Time,          // from here ...
    pub until: Time,         // ... to the next frame's time this picture is shown
    pub picture: &'a RgbImage,
}
/// Every frame shown inside `range`, in order, upright; the first one's `time` is `range.start`,
/// the last one's `until` is `range.end`. One seek, software decoding, cancel-aware.
pub fn source_frames(path, asset, range: Range<Time>, long_side: u32, cancel: &AtomicBool,
    visit: &mut dyn FnMut(SourceFrame<'_>) -> ControlFlow<()>) -> Result<AnalysisStats, MediaError>;
```

The seek and back-off code is shared with `analysis_frames`. A frame without a timestamp follows the
previous one by the nominal frame duration. Proxies keep the source's timestamps, so a path fits them too.

### 5.2 Cuts (`vision::scenes`)

```rust
impl SceneDetector {
    pub fn new() -> Self;
    /// Feeds one frame; returns the time of a cut once it is certain (a few frames later).
    pub fn push(&mut self, time: Time, rgb: &[u8], width: u32, height: u32) -> Option<Time>;
    pub fn finish(&mut self) -> Option<Time>;
}
```

1. The picture is averaged down to a long side of 160 (callers may pass 640).
2. Score of a step: mean absolute RGB difference plus the distance of the colour histograms.
3. A cut is a local maximum above a floor and above a multiple of the mean of the other steps
   within ±0.5 s, so a shaky or fast scene raises its own threshold.
4. **Flash:** when one of the next three frames is close to the frame *before* the step, it is not a cut.
5. Scenes last at least 0.5 s. The cut is the time of the first frame of the new scene.

### 5.3 Motion (`vision::motion`)

```rust
impl MotionEstimator {
    pub fn new() -> Self;
    /// Motion of the picture from the previous frame to this one; `None` = not reliable (or first).
    pub fn push(&mut self, frame: GreyImage) -> Option<app_core::motion::MotionStep>;
}
```

Grey pictures with a long side of 640. Up to 200 corners (minimum eigenvalue, spread over a grid of
cells), pyramidal Lucas-Kanade forward and back (a point that does not return within 0.5 px goes), RANSAC
over point pairs with a fixed seed, least squares over the inliers. Unreliable: fewer than 12 inliers, under
40 % of the points, or inliers in one corner of the picture only. An unreliable step and a step over a cut (the same pass
feeds `SceneDetector`) count as no motion.

## 6. Stabilisation

**Picture.** In coordinates centred on the picture, in picture heights, frame `t` has the summed motion
`P(t)`; `S(t)` is `P` smoothed, `C = S - P` per component. The stabilised picture `y` shows the source at
`x = e^-C.s R(-C.angle) (y / zoom - C.d)`; `StabilizeMap::to_source` is that map on unit squares.

- **Smoothing:** a straight line fitted to the samples within ±3 sigma with Gaussian weights, read at the
  frame's time. A steady pan stays exactly as it is, also at the ends of the path, where a plain average
  would lag behind. Sigma in media time:

  | Level | Sigma | Largest zoom |
  |---|---|---|
  | Light | 0.3 s | 1.08 |
  | Medium | 0.7 s | 1.15 |
  | Strong | 1.5 s | 1.30 |

- **Zoom:** the smallest that keeps all four corners inside the source for every frame of the used range
  (closed form per frame), up to the cap.
- **No borders, ever:** where the cap is not enough, all of `C` is scaled down for that frame, just until the
  corners are inside.
- **Outside the path** (a clip extended later, a long transition handle) the last correction fades to none
  within 0.5 s. The zoom stays, so nothing jumps. An analysis covers the used range plus 1 s on both
  sides, inside the media.

**Rendering.** `LayerPlan.stabilize: Option<StabilizeMap>`, only for video content. `layer.wgsl` gets the rows
`source0` and `source1`, applied to the UV after the crop `mix`; the default rows are the identity, which is
exact, so no golden frame changes. The three `layer_uniforms` calls (layer, transition side, blurred
background) pass it. `on_canvas_size` multiplies by the **constant** `zoom`, never by the map of the
frame: a size that changed with every frame would make new textures all the time. Preview and export share
all of it, and the plan's text is part of the render cache's hash, so a change of level renders anew.

**Known limits:** a mask, a frame or a vignette on the same clip moves with the raw picture (put it on
an adjustment layer or a compound); a subject that fills the picture is taken for the background; motion
blur of the shake stays.

## 7. Auto reframe (`app_core::tracking::reframe`, pure)

```rust
pub struct SubjectScene { pub range: Range<Time>, pub subject: Option<RegionTrack> }   // media time
pub struct Reframe { pub scale: f32, pub position: Animated<Vec2> }
/// `Ok(None)`: the picture has the canvas ratio, there is nothing to choose.
pub fn reframe(project: &Project, clip: &Clip, scenes: &[SubjectScene]) -> Result<Option<Reframe>, ReframeError>;
```

1. **Size:** `fit = Fill` and the smallest constant scale that covers the canvas in every frame: 1 without
   rotation, its own value with it (`fill` ignores rotation). A mirroring sign, crop, rotation, flip and
   stabilisation stay, with their keys. In/out animations are not counted in.
2. **Path:** per project frame, the position that puts the subject on the canvas centre (`canvas_point` at
   position 0). Then a dead zone (the view rests while the subject is within 8 % of the canvas from the
   centre) and a Gaussian of 0.6 s, inside one scene each.
3. **Clamp:** along the picture's own axes, so the canvas is covered at every rotation. A side without spare
   picture stays centred. The clamp comes after the smoothing.
4. **Keys:** thinned like Follow, `Linear` inside a scene; the last key of a scene is `Hold` and the next
   scene starts with a key on its first frame. Where crop or rotation have keys, the thinned path is clamped
   again per key and the tolerance is taken off the spare picture.

**Subject.** *Automatic:* `source_frames` at a long side of 640 feeds the scene detector and, for grid
points of the 15 fps face grid that are not in `faces-v1.json`, the face detector (the point `k` belongs to
the frame with `time <= k < until`). `track_faces` runs per scene; the face with the largest summed
area is its subject; a scene without one is centred. *A tracked object:* no analysis at all, the clip is
one scene and the end positions hold where the object is not tracked.

The face cache moves from `face_blur.rs` to `src-tauri/src/faces.rs` with its `Detect` seam and is shared.
A run that saves reads the file again first and adds its frames, so two jobs do not lose each other's work.

## 8. IPC and jobs

```rust
#[tauri::command] pub fn start_scene_detection(state, clip: ClipId) -> Result<JobId, IpcError>;
#[tauri::command] pub fn start_stabilization(state, clip: ClipId, level: StabilizeLevel) -> Result<JobId, IpcError>;
/// Changes the level (`unavailable` when no path covers the clip) or turns it off (always works).
#[tauri::command] pub fn set_stabilization(app, state, clip: ClipId, level: Option<StabilizeLevel>) -> Result<(), IpcError>;
#[tauri::command] pub fn start_auto_reframe(state, request: AutoReframeRequest) -> Result<JobId, IpcError>;

pub struct AutoReframeRequest { pub clips: Vec<ClipId>, pub region: Option<TrackedRegionId> }

#[derive(Event)] pub struct SceneDetectionReport { pub job_id: JobId, pub clip: ClipId, pub cuts: u32 }
#[derive(Event)] pub struct StabilizationReport { pub job_id: JobId, pub clip: ClipId, pub zoom: f32 }
#[derive(Event)] pub struct AutoReframeReport { pub job_id: JobId, pub reframed: Vec<ClipId>,
    pub without_subject: Vec<ClipId>,   // reframed too, but centred
    pub unchanged: Vec<ClipId> }        // already the canvas ratio
```

`ClipView.motion_covered: bool`: a stored path covers the clip's used range, so the UI calls
`set_stabilization` instead of starting a job. Level and zoom are in `ClipView.visual.stabilize`.

| `JobKind` | `JobStage` | Progress | Longest source range |
|---|---|---|---|
| `SceneDetection` | `detectingScenes` | media time done | 60 min |
| `Stabilization` | `analyzingMotion` | media time done | 54 000 frames (30 min at 30 fps, 15 at 60) |
| `AutoReframe` | `findingSubject` | media time done over all clips | 60 min in total |

- Each kind has a `JobSlot` (`busy`) and a below-normal thread; quit cancels. Reports come before
  `job-finished`, also when nothing changed.
- **Immediate errors:** `busy`; `invalidEdit` (not a video media clip, looping still, compound; a region with
  more than one clip or of other media); `trackLocked`; `unavailable` (offline, too long).
- **While it runs:** a clip that was trimmed, retimed or deleted gives `stale` for cuts and reframe; moving
  it is fine. The path of a stabilisation belongs to the media: it is applied to the clip as it is now, and
  only a deleted clip or other media is `stale`. A project replaced meanwhile ends `cancelled`.
- **Where a cut goes:** the first project frame that shows the other side of it. `offset_of_content` finds
  the place (speed, curves, reverse), `frame_sample_time` of the neighbouring frames settles it. A piece
  shorter than one frame is not made.

## 9. UI

`features/framing/framingStore.ts` (three jobs, toasts, pure helpers) and `framingSync.ts` (events, started
in `App.tsx`); `inspector/FramingSection.tsx` with `StabilizeRow`, `ReframeRow` and `SceneCutsRow`, built on
`InlineJobProgress`; one entry in `registry.ts` after `transform`; `menus.ts` entries `sceneCuts` and
`autoReframe` (video clips only). Buttons are off while a job of the kind runs. History, job kind and stage names,
errors and toasts in `en.ts` and `pl.ts`.

## 10. Performance

On the dev PC, release build, from the jobs' log lines (decoding and vision time apart):

- Stabilising 1080p30 takes at most half the clip's length; motion estimation at most 8 ms a frame.
- Scene detection at most 1 ms a frame on top of decoding.
- `stabilize_map` at most 20 microseconds per layer (`Strong`, 60 fps), so 1080p30 playback with four
  tracks still drops no frames on a mid-range iGPU.
- `set_stabilization` runs on the main thread: at most 50 ms for the longest path, else it becomes a job.

## 11. Tests

- **`app-core`:** quantising with the error carry, schema 23 fixture, validation, every command with undo (also in
  an open compound), pasted attributes, cuts with speed, curve, reverse and trims. Property tests: no corner of a
  stabilised frame lies outside the source; a steady pan gets no correction; `canvas_point` undoes
  `to_source`; a reframed canvas is covered between keys too, for any crop, flip and rotation.
- **`vision`, synthetic:** cuts in noise, pans, shake and flashes; known similarity transforms within 0.1 px and
  0.02 degrees with a moving foreground; flat, black and cut frames are unreliable.
- **`engine`:** `source_frames` on `hevc-portrait-cw90-vfr.mov`, `vfr-audio-offset.ts` and from the middle of a GOP
  (each frame once, with the reader's times); goldens of a stabilised frame with crop and flip and with the
  blurred background, preview equal to export; old goldens unchanged.
- **`src-tauri`:** each job to its edit, no result, `stale`, refusals, cancel; reframe with a fake detector and a
  warm cache. **Vitest:** the section's states, menu entries, toasts.
- **E2E:** `26-scene-cuts`, `27-stabilization` (jitter falls, off restores it), `28-auto-reframe` (`face-pan-2s.mkv` to
  9:16, the face stays in view). New tiny fixtures `scene-cuts.mp4` and `shaky.mkv` from `generate.sh`.
- **Manual, open:** hand-held phone footage (thresholds, rolling shutter), edited videos, a talking head to 9:16.

## 12. Documents and tasks

Update with the code: `docs/architecture/` 02 (fields, invariants), 03 (commands), 04 (schema 23), 05 (IPC,
jobs), 06 (`source_frames`, faces cache, `vision`), 07 (layer pass, placement), 08 (section, stores);
`docs/feature-catalog.md` (F3.34, F3.40, F3.41); `docs/testing-e2e.md`.

| Step | Agent | Content | Needs |
|---|---|---|---|
| B1 | backend | `source_frames`, `vision::scenes`, fixtures | |
| B2 | backend | `split_at_scene_cuts`, job, IPC, bindings | B1 |
| B3 | backend | `motion.rs`, schema 23, `stabilize`, commands, validation | |
| B4 | backend | `StabilizeMap` in `placement`, plan, compositor, `layer.wgsl`, goldens (paths made by hand) | B3 |
| B5 | backend | `vision::motion`, stabilisation job, IPC, `motion_covered`, bindings | B1, B3, B4 |
| B6 | backend | `faces.rs` moved out, `tracking::reframe`, `AutoReframe`, job, IPC, bindings | B1, B4 |
| F1 | frontend | `framingStore`, section with the scene-cut row, menu entry, strings, e2e 26 | B2 |
| F2 | frontend | stabilisation row, e2e 27 | B5 |
| F3 | frontend | reframe row, menu entry, e2e 28 | B6 |

No work for `devops`: no new crate in the tree, no model, no installer change.
