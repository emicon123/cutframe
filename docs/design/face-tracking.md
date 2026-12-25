# Design: automatic face tracking with a tracked blur

- **Status:** Proposed (task 0765). After implementation this file is a record, not a spec.
- **Date:** 2026-12-15
- **Decision record:** ADR-0013 (YuNet ONNX, embedded; `tract-onnx`; new crate `crates/vision`;
  classical tracking). **Backend spike first** (ADR-0013 "Backend spike").
- **Features:** F3.39 (tracked privacy blur, faces). Phase 2 (§13, not in this task's must-have):
  F3.38 (track any region, let a text/sticker/effect follow it).
- **Builds on:** `effects.md` §4.2 (effect instances), §5.2 (clip effects run in source space),
  the `privacy-blur` package (F2.42); `captions.md` §4.1 (dedicated job, slot, `edit_when_idle`,
  report event); `media-import.md` (`JobManager`, preview cache); ADR-0003, ADR-0004, ADR-0006,
  ADR-0008.

## Decisions

| Topic | Decision | Rejected (why) |
|---|---|---|
| What the result is | One ordinary `privacy-blur` instance per face, its `center`, `width`, `height` and `mix` keyframed | A new "face blur" package or engine feature (a second region-blur path; ADR-0008 says effects are data); one instance with N regions (a face cannot be deleted or tweaked on its own) |
| One click | `startFaceBlur` runs analysis **and** applies the result when it ends, like `startTranscription` | Analyse, then a second "apply" command from the UI (two round trips, a stored result to reference, no benefit: undo removes it in one step) |
| Undo | One command `AddFaceBlurs` = one history entry `blurFaces`; the analysis itself is not history | A `Batch` of `AddEffect` + hundreds of `SetEffectParam` (no command sets a whole keyframe list; huge history entry) |
| Where keyframes are made | Pure `app_core::tracking::region_keyframes` inside `AddFaceBlurs::apply`, from tracks in **media time** | Converting in the shell (model logic outside `app-core`); storing timeline times in the job result (stale when the clip is trimmed or retimed while the job runs) |
| Time mapping | Sample the clip on its own timeline frame grid and look the track up at `Clip::source_time(t)` | Inverting the speed/reverse mapping (more cases, same result) |
| Face absent | `mix` keyframes 1 / 0 with `Hold` easing | A new `enabled` keyframe (not animatable today) |
| Cache | Raw per-frame detections per media file in the preview cache folder (`faces-v1.json`), on a fixed media-time grid | Caching tracks or keyframes (depend on the clip range; tracking is cheap anyway); a database |
| Model delivery | Embedded (`include_bytes!`, 230 KB) | Download on first use (ADR-0013) |

## 1. Goal and non-goals

**Goal.** With a video (or photo) clip selected, the user clicks **Blur faces** in the inspector.
A progress line appears with Cancel. When it finishes, every face in the clip has its own
"Blur or pixelate region" row in the clip's effects, whose ellipse follows the face in preview and
export. Each row is an ordinary effect: hide it, delete it, change mode/strength/feather, or move
keyframes by hand. Ctrl+Z removes all of them at once.

**Non-goals (this task).** Tracking user-drawn regions, number plates or other objects; text or
stickers following a track (phase 2, §13). Recognising *who* a face is, excluding some faces
automatically, re-identifying a face after it left the frame for more than 1 s (it becomes a new
row). Stabilisation, reframe, scene detection (task 0770). Speed curves (task 0640: the mapping in
§5.3 is written so it keeps working when `Clip::source_time` grows them). Tracking on compound clips,
adjustment clips, text, shapes and colour clips. An on-preview handle for the region (F2.42 gap,
separate).

## 2. User flow

1. Select one clip on a video track whose source is a video or image file (or a freeze frame).
2. Inspector → Effects section → **Blur faces** row: a Blur / Mosaic toggle (default Blur), a
   Strength slider (manifest range 0.005-0.15, default 0.04) and the **Blur faces** button.
   The button is disabled with a tooltip when the track is locked, the media is offline, another
   face analysis runs, or several clips are selected.
3. Click → `startFaceBlur`. The row turns into "Finding faces… 42 %" with a progress bar and
   **Cancel** (Esc does not cancel; it is a background job). The user may keep editing,
   playing and even select another clip; the row shows the progress only for the analysed clip.
4. Finish:
   - faces found → the rows appear in the effect stack, toast "Blurred 3 faces" (plural forms in
     Polish), plus "8 largest faces blurred, 2 more skipped" when the cap hit (§5.4);
   - no faces → toast "No faces found in this clip"; no history entry;
   - cancelled → nothing changes, no toast; partial detections stay in the cache, so a retry
     continues where it stopped;
   - error → the usual error toast (`IpcError.kind`).
5. Undo (Ctrl+Z / Edit → Undo "Blur faces") removes every row added by that run; redo restores
   them with the same instance ids.
6. Running it again on the same clip adds another set (it does not replace). The cached detections
   make a re-run near-instant, so "undo, change style, run again" is the way to change all at once.

No keyboard shortcut (rare action).

## 3. Model changes (`app-core`)

### 3.1 Types (`crates/app-core/src/tracking.rs`, new, pure)

```rust
/// One observation of a tracked region in the upright source picture (effect source space,
/// `effects.md` §5.2): `center` in 0..1 of the picture (x right, y down), `size` = width and
/// height as fractions of the picture's width and height (the `privacy-blur` convention).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegionSample {
    /// Media time of the frame, flicks.
    pub time: Time,
    pub center: Vec2,
    pub size: Vec2,
}

/// A region followed over time (one face). Invariant: at least one sample, sorted by `time`,
/// unique times, all values finite. Consecutive samples are at most `MAX_SAMPLE_GAP` apart
/// (the tracker bridges or splits longer gaps), so the region is visible from the first to the
/// last sample and absent elsewhere.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegionTrack {
    pub samples: Vec<RegionSample>,
}

/// The keyframed values of one region on one clip (clip-local flicks, like every keyframe).
#[derive(Debug, Clone, PartialEq)]
pub struct RegionKeyframes {
    pub center: Animated<Vec2>,
    pub width: Animated<f32>,
    pub height: Animated<f32>,
    /// 1 while the region is visible, 0 elsewhere (`Hold` keys); constant 1 when visible over
    /// the whole clip.
    pub visible: Animated<f32>,
}

pub struct KeyframeOptions {
    /// Grid step for candidate keys: one frame of the project rate.
    pub step: Time,
    /// Max deviation of linear interpolation from the dense curve, in picture fractions.
    pub center_tolerance: f32, // default 0.004
    pub size_tolerance: f32,   // default 0.008
    /// The blur covers more than the detector's box: forehead, hair, chin, ears.
    pub pad: Vec2,             // default (1.5, 1.6), applied to width and height
    /// Clamp of width/height to the package range.
    pub size_range: (f32, f32), // privacy-blur: 0.02..=1.0
}
pub const MAX_SAMPLE_GAP: Time = Time::from_seconds(1);
```

`RegionTrack::check()` validates the invariant (used by the command).

### 3.2 Pure conversion

```rust
/// Keyframes of `track` on `clip` (media clip, freeze clip). `None` when the region is never
/// visible inside the clip's used source range.
pub fn region_keyframes(clip: &Clip, track: &RegionTrack, options: &KeyframeOptions)
    -> Option<RegionKeyframes>;
```

Algorithm (deterministic, no floats in time):

1. **Candidates:** local times `t_j = j * step` for `j = 0..` while `t_j < clip.duration`, plus
   the last frame `clip.duration - 1 flick` rounded down to the grid. Media time
   `s_j = clip.source_time(clip.start + t_j)` (handles trim, constant speed, reverse, freeze; speed
   curves later for free).
2. **Lookup:** for each `s_j`, the track's value by linear interpolation between the two samples
   around it; visible iff `first.time - h <= s_j <= last.time + h` with `h` = half the analysis
   step (§5.1) so the first and last analysed frames count fully; outside `[first, last]` but
   inside `h` the end sample holds. Size is multiplied by `pad` and clamped to `size_range`;
   centre is not clamped (a face half out of the picture keeps its true centre).
3. **Visibility runs:** maximal runs of visible candidates. If no run: `None`. If one run covers
   every candidate: `visible` is constant 1. Otherwise `visible` gets a `Hold` key at the start of
   each run (value 1) and at the first candidate after it (value 0), plus a key at 0 if the clip
   starts invisible (value 0).
4. **Thinning per run:** Ramer-Douglas-Peucker over the run's candidates, error = max over
   intermediate candidates of `max(|Δcenter.x|, |Δcenter.y|) / center_tolerance` and
   `max(|Δw|, |Δh|) / size_tolerance` against linear interpolation between kept keys; keep a key
   where the error exceeds 1. The first and last candidate of each run are always kept. One shared
   key set for centre, width and height (simpler keyframe lanes in the UI; the size usually moves
   with the centre). Easing `Linear`; keys in invisible stretches are not emitted (the values hold
   from the nearest run, invisible anyway).
5. A single-sample track (photo, freeze clip) gives constants, no keyframes.

Expected density: 2-6 keys per second for a walking subject, fewer for a talking head.

### 3.3 Command `AddFaceBlurs` (`command/effects.rs`)

```rust
/// Adds one `privacy-blur` instance per face track to `clip` (`startFaceBlur`, F3.39): appended
/// to the stack in track order, keyframes from `region_keyframes` evaluated against the clip as
/// it is at `apply` time. Tracks never visible inside the clip are skipped; if none is left the
/// command fails with `NothingToEdit` (the job reports 0 faces instead of applying).
/// Instance ids derive from `seed` and the track index, so redo recreates them.
pub struct AddFaceBlurs {
    clip: ClipId,
    effect: EffectRef,          // privacy-blur, the installed version
    settings: EffectSettings,   // mode, strength (shape stays the default ellipse)
    tracks: Vec<RegionTrack>,
    options: KeyframeOptions,   // step from the project frame rate
    seed: EffectInstanceId,
    previous: Option<Vec<EffectInstance>>,
}
impl AddFaceBlurs {
    pub fn new(clip, effect, settings, tracks, options) -> Self;
    /// Ids of the instances `apply` adds, in order (for the report).
    pub fn instance_ids(&self, project: &Project) -> Vec<EffectInstanceId>;
}
```

- **Label:** new `HistoryLabel::BlurFaces` (UI text "Blur faces" / "Rozmycie twarzy").
- **Errors:** unknown clip (`ClipNotFound`), clip that does not hold effects or is not a media
  video/image or freeze clip (`InvalidValue`), locked track (`TrackLocked`), invalid tracks or
  settings (`InvalidValue`), nothing visible (`NothingToEdit`).
- **Instance contents:** `EffectInstance::new(id, effect, &settings)` then
  `params["center"] = Animated<ParamValue::Point>` (each `Keyframe<Vec2>` mapped to
  `Keyframe<ParamValue>`), `params["width"]`, `params["height"]` (`ParamValue::Number`),
  `mix = visible`. Every keyframe time is within `0..=clip.duration` (invariant of `Animated`).
- The param ids `center`, `width`, `height` and the package id live as constants next to the
  command (`PRIVACY_BLUR`, ...); the shell checks the installed manifest still has them (§4).
- **Clip edits later** (trim, split, speed, reverse) treat these keyframes like any other effect
  keyframes: they stay at their clip-local times. That is today's behaviour for every keyframe and
  is acceptable; the help text tells the user to trim before blurring. (A re-run after a trim is
  instant thanks to the cache.)

One undo step = all instances of one run.

## 4. IPC changes

### 4.1 Command

```rust
/// Blur or mosaic for the faces (the `privacy-blur` `mode` choice ids).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum FaceBlurMode { Blur, Mosaic }

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FaceBlurRequest {
    pub clip: app_core::ClipId,
    pub mode: FaceBlurMode,
    /// `privacy-blur` `strength`, 0.005..=0.15.
    pub strength: f32,
}

/// Finds the faces in `request.clip`, tracks them and adds one tracked `privacy-blur` per face
/// as one undoable edit (`AddFaceBlurs`, history `blurFaces`); returns the job id at once.
/// Progress: `jobProgress` with stage `detectingFaces` (analysed frames / frames to analyse;
/// cached frames count as done at once). Then `faceBlurReport`, then `jobFinished`.
/// Errors (immediate): `busy` (a face analysis runs), `invalidEdit` (unknown clip, not a video or
/// image clip, strength out of range, several issues), `trackLocked`, `unavailable` (media offline,
/// `privacy-blur` not installed or without the expected params, the source range longer than
/// 60 minutes). Job errors: `cancelled`, `decodeFailed`-style media errors mapped as for previews
/// (`unavailable` / `io`), `invalidEdit` (the clip was deleted or became unsuitable while the
/// job ran), `trackLocked`, `internal` (model failed to load).
#[tauri::command] #[specta::specta]
pub async fn start_face_blur(state: State<'_, AppState>, request: FaceBlurRequest)
    -> Result<JobId, IpcError>;
```

Cancel is the existing `cancelJob(id)`. Quit cancels the running face job without asking (like
transcription).

### 4.2 Job stage and event

```rust
// ipc/types.rs, JobStage:
    /// Face blur: decoding the clip's frames and finding faces; progress is analysed grid frames
    /// done / total.
    DetectingFaces,

// ipc/events.rs
/// A face blur finished successfully, emitted once just before its `job-finished` `Ok`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct FaceBlurReport {
    pub job_id: JobId,
    pub clip: app_core::ClipId,
    /// Instances added, in stack order (empty when no face was found; nothing was applied).
    pub effects: Vec<app_core::EffectInstanceId>,
    /// Faces found but not blurred because of the cap (§5.4).
    pub skipped: u32,
}
```

Event name `face-blur-report` (kebab-case, ADR-0003). `jobProgress` is throttled by the existing
job machinery (no new frequency). No frames, no detections and no keyframes cross IPC: the UI sees
the new instances in the next `ProjectState`.

### 4.3 MCP

Not in this task. A later `blur_faces` tool (task 0920) can call the same `face_blur::start`.

## 5. Engine and analysis impact

### 5.1 Frame grid and sizes

- **Analysis grid:** media times `g_k = k * GRID`, `GRID = 1/15 s = 47 040 000 flicks` (exact).
  Sources above 15 fps are thinned to the grid; sources below it use every frame (a frame is
  assigned to the grid point it covers). A frame at grid point `k` is the frame shown at `g_k`
  (sample-and-hold, like playback).
- **Range:** the clip's used source range `[source_in, source_end)` (reverse and speed only change
  the order and rate it is shown in), widened by one grid step at both ends so interpolation at
  the clip edges has a neighbour.
- **Analysis size:** upright picture (rotation metadata applied, i.e. the effect's source space),
  long side 640, letterboxed into `W x H` = the scaled size rounded up to multiples of 32
  (1920 x 1080 → 640 x 360 → padded to 640 x 384). Photos and freeze frames use long side 1280
  (single frame; finds smaller faces in group photos). Detector coordinates are mapped back to
  0..1 of the unpadded picture.

### 5.2 Frame source (`engine`, new public function)

`crates/engine/src/media/analysis.rs`:

```rust
/// Decodes `asset`'s video frames upright at `long_side`, forward from `range.start`, and calls
/// `visit(grid_index, &RgbImage)` once per grid point of `grid` inside `range` whose index is not
/// in `skip` (cached). Seeks once, then decodes forward; it seeks again only across a cached gap
/// longer than 2 s. Images and animated WebP: one call at index 0. Cancel-aware.
pub fn analysis_frames(
    path: &Path, asset: &MediaAsset, range: Range<Time>, grid: Time, long_side: u32,
    skip: &dyn Fn(i64) -> bool, cancel: &AtomicBool,
    visit: &mut dyn FnMut(i64, &RgbImage) -> ControlFlow<()>,
) -> Result<AnalysisStats, MediaError>;
```

It reuses `VideoReader`, `frame_to_rgb` and `RgbImage::rotated` (the filmstrip path), so HDR
sources are tone-mapped exactly like posters and filmstrips (good enough for detection). It uses
the reader's own decoder (not the preview's `ReaderPool`), so analysis never competes with
playback for cached readers. No render-graph, shader, audio-thread or export change.

### 5.3 Detection and tracking (`crates/vision`, new, ADR-0013)

```rust
pub struct FaceDetector { /* tract runnable per input size */ }
impl FaceDetector {
    pub fn new() -> Result<Self, VisionError>;                   // loads the embedded model
    /// Faces in an RGB8 picture, coordinates in 0..1 of that picture.
    pub fn detect(&mut self, rgb: &[u8], width: u32, height: u32) -> Result<Vec<Face>, VisionError>;
}
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Face { pub center: Vec2, pub size: Vec2, pub score: f32 }

pub struct TrackerOptions { // defaults
    pub min_score: f32,      // 0.6
    pub nms_iou: f32,        // 0.3 (inside detect)
    pub match_iou: f32,      // 0.3
    pub max_gap: Time,       // 1 s: a track survives this long without a detection
    pub min_length: Time,    // 0.3 s: shorter tracks are dropped (false positives)
    pub min_detections: u32, // 3 (photos: 1)
    pub min_detection_ratio: f32, // 0.5 (MIN_DETECTION_RATIO)
}
/// Links per-grid-frame detections into tracks (media time).
pub fn track_faces(frames: &[(Time, Vec<Face>)], options: &TrackerOptions) -> Vec<RegionTrack>;
```

`track_faces`, all pure:

1. Walk frames in time order. Each live track predicts its box at this frame (last position plus
   velocity of its last two observations, velocity damped by half per missed frame).
2. Cost matrix = `1 - IoU(predicted, detection)`; a pair is allowed when IoU ≥ `match_iou` or the
   centre distance ≤ 0.5 × the larger box's width (fast motion at 15 fps). Greedy assignment by
   ascending cost (a handful of faces: no Hungarian needed).
3. Unmatched detections start tracks; tracks unmatched for longer than `max_gap` end.
4. Per ended track: drop it if shorter than `min_length`, with fewer than `min_detections`, or
   if fewer than `min_detection_ratio` (half) of the grid frames from its first to its last
   detection have a detection of their own (a flickering false face, e.g. a cartoon face on a
   poster behind the speaker, found in the real-clip check of 2026-12-15, is mostly gap fill);
   fill missed grid frames by linear interpolation; smooth with a centred moving average
   (centre over 5 samples, size over 9 samples, shrinking at the ends) to remove detector jitter;
   output one `RegionSample` per grid frame.
5. Order tracks by first appearance, then by size (largest first) for ties; deterministic.

### 5.4 Limits

- At most **8 face tracks** per run; if more, the 8 with the largest `duration × mean area` are
  kept and the rest counted as `skipped`. Each `privacy-blur` instance is three passes at source
  size (§8).
- Source range at most 60 minutes (like transcription).

### 5.5 Cache

- New `engine::media::cache::Product::Faces` → `faces-v1.json` in the asset's preview cache
  folder (keyed by the fingerprint hash, evicted with the asset's other previews, versioned by the
  file name).
- Content: `{ "detector": "yunet-2026may", "grid": 47040000, "longSide": 640,
  "frames": { "<k>": [[cx, cy, w, h, score], ...], ... } }` — one entry per analysed grid index,
  an empty array for "analysed, no face". Different `detector`, `grid` or `longSide` → ignored and
  overwritten.
- The job loads it, skips cached indices, and writes it back (temp + rename) at the end, also
  after a cancel or an error, so finished work is kept.
- Raw detections are stored with scores above 0.3, so a later change of `min_score` does not need
  a re-analysis.

### 5.6 Job (`src-tauri/src/face_blur.rs`, new)

Modelled on `captions.rs`: a `FaceBlurSlot` (one at a time, `busy`), `JobManager::start_dedicated`
with `ThreadPriority::BelowNormal`, stage `DetectingFaces`. Body:

1. From the snapshot: clip, its media asset and path, used source range (+1 grid step each side).
2. Load the cache; compute the grid indices; `set_progress(cached, total)`.
3. `engine::media::analysis::analysis_frames(...)`: for each frame `detector.detect(...)`, store
   in the cache map, `step_done`. Cancel → write cache → `Cancelled`.
4. `vision::track_faces` over the range's grid frames → tracks; cap (§5.4).
5. No tracks → report with empty `effects`, `Ok`.
6. `edit_when_idle`: if the project id changed → `Cancelled`; else
   `doc.execute(AddFaceBlurs::new(clip, privacy_blur_ref, settings, tracks, options))`
   (step = one frame of the project rate). Map `NothingToEdit` to an empty report.
7. Emit `face-blur-report`, finish `Ok`.

A trait seam `Detect` (like `Recogniser`) lets the shell tests use a fake detector.

### 5.7 Preview / export parity

Nothing new renders: the result is `privacy-blur` instances with keyframes, which the single
render graph already evaluates identically in preview and export.

## 6. UI impact

- `ui/src/features/effects/faceBlur.ts` (new): the job state (`{ jobId, clip, progress } | null`),
  `startFaceBlur(clip, mode, strength)`, listeners for `jobProgress` (stage `detectingFaces`),
  `faceBlurReport` (toast text, remembered until `jobFinished`) and `jobFinished` (clear, error
  toast unless `cancelled`). Started from the same place `startCaptionSync` is started.
- `ui/src/features/inspector/FaceBlurRow.tsx` (new), rendered at the top of `EffectsSection` for
  a single selected clip whose source is video/image media or a freeze: mode toggle, strength
  slider, button; while running for this clip, progress bar + Cancel (`cancelJob`). Mode and
  strength are remembered per session in the store (not preferences).
- Toasts: "Blurred {n} faces" (en plurals; pl: "Rozmyto {n} twarz / twarze / twarzy"),
  "No faces found in this clip" / "Nie znaleziono twarzy w tym klipie", "{n} more faces skipped" /
  "Pominięto jeszcze {n} twarzy". Button "Blur faces" / "Rozmyj twarze"; progress
  "Finding faces…" / "Szukanie twarzy…"; tooltip hint "Trim the clip first: blur follows the faces
  in the trimmed part." / Polish equivalent. History label `blurFaces` → "Blur faces" /
  "Rozmycie twarzy".
- The new instances appear as ordinary rows in the effect stack (existing UI); keyframe lanes
  show their keys. Nothing draws over the preview.
- `data-testid`s: `face-blur-button`, `face-blur-mode`, `face-blur-strength`,
  `face-blur-progress`, `face-blur-cancel`.

## 7. Project file

No `schemaVersion` change: the result is existing `EffectInstance` data (params with keyframes,
`mix` keyframes). No migration, no new fixture. The cache is outside the project.

## 8. Performance budget

Reference: the dev PC (Windows 11, 6-8 core desktop CPU) and a mid-range iGPU laptop for playback.

| Case | Budget | Measured by |
|---|---|---|
| Detection, one 640 x 384 frame, release | ≤ 15 ms | `cargo test -p vision --release -- --ignored timing` |
| Analysis of `phone-1080p-h264-sdr-30s.mp4` (450 grid frames) | ≤ 15 s first run, ≤ 0.5 s cached | `info` log line `faces analysed` (frames, cached, decode ms, detect ms, tracks) |
| Analysis of `phone-android-4k60-hevc-30s.mp4` | ≤ 45 s (decode bound) | same log line |
| Playback, 1080p30 clip with 3 tracked blurs | no dropped frames on the iGPU laptop | the preview's dropped-frame counter in `pnpm dev`, manual |
| Playback, 4K clip with 3 tracked blurs | no worse than 3 manual `privacy-blur` instances today | same |
| UI | stays responsive while analysing (below-normal thread, one tract thread) | manual |

## 9. Test plan

**`app-core` (`cargo test -p app-core`)**
- `region_keyframes`: identity clip (speed 1, no trim) reproduces a linear track with 2 keys;
  trimmed clip only covers the used range; speed 2x halves key times; reverse mirrors them;
  freeze/photo gives constants; track partly outside the clip → `visible` hold keys at the right
  frames; track entirely outside → `None`; sizes padded and clamped; all key times in
  `0..=duration`, sorted, unique.
- Proptest: for random tracks and clip mappings, every candidate's interpolated value of the
  thinned keys is within tolerance of the dense value (RDP guarantee), and visibility matches.
- `AddFaceBlurs`: apply adds N instances in order with derived ids; undo restores the stack
  exactly; redo gives the same ids; locked track, non-media clip, invalid track, no visible track
  → errors with the project unchanged; one history entry `BlurFaces`; serialization round-trip of
  a project with the result (insta snapshot of one instance).

**`vision` (`cargo test -p vision`)**
- Model SHA-256 matches `models/SOURCE.md`.
- Detector on the committed fixture `crates/vision/tests/fixtures/faces-pd.jpg` (public-domain
  photo, 2-3 faces, at most 60 KB; source URL and licence in `tests/fixtures/README.md`; decoded
  in the test through `engine` as a dev-dependency, like `speech`): finds each face, boxes within
  2 px (at analysis size) of OpenCV `FaceDetectorYN` reference values recorded in the test; a
  blank and a `testsrc2`-like picture → no faces.
- `track_faces` on synthetic detection sequences (pure): two crossing faces keep their identity;
  a 0.5 s miss is bridged, a 1.5 s miss splits the track; a 2-frame false positive is dropped;
  jitter is smoothed (variance drops); deterministic order.
- Ignored timing test (§8).

**`engine`**
- `analysis_frames` on committed fixtures: grid indices for a 30 fps and a 10 fps source; rotation
  fixture comes out upright; `skip` avoids decoding; cancel stops.
- Golden frame `privacy-blur-keyframed`: a clip with a `privacy-blur` whose centre is keyframed
  (as `AddFaceBlurs` produces) rendered at two times → the blurred ellipse moves; preview and
  export renderer agree (existing golden harness).

**`src-tauri`**
- Job with a fake `Detect`: progress counts, cache written and reused (second run decodes
  nothing), cancel keeps the cache and changes nothing, project replaced → cancelled, clip deleted
  meanwhile → `invalidEdit`, zero faces → empty report and no history entry, 9 faces → 8 applied,
  `skipped: 1`.
- A real-model integration test on a tiny committed clip
  `crates/engine/tests/fixtures/media/face-pan-2s.mkv` (the public-domain still panned by the
  generator script, 320 x 180, MJPEG or MPEG-4 Part 2 — LGPL encoders — at most 150 KB): one track
  whose centre moves left to right.

**UI (Vitest)**
- `FaceBlurRow`: visible only for suitable single clips; disabled states and tooltips; click calls
  `startFaceBlur` with mode and strength; progress and Cancel for the running clip only; report →
  the right toast text (plural forms en/pl); `cancelled` → no toast.

**End-to-end (`pnpm e2e`)**
- `e2e/specs/NN-face-blur.spec.ts`: imports `faces-pan-10s.mp4` from `CUTFRAME_TEST_MEDIA` (skips
  when unset), clicks Blur faces, waits for the report, checks the effect rows (count ≥ 1) and that
  undo removes them, and reads a preview pixel inside the face box at two times (blurred: low local
  variance compared with the unblurred original).
- **Test media:** the generated set is synthetic (`testsrc2`, no faces). `scripts/generate-testmedia.ps1`
  gains `faces-pan-10s.mp4` (1080p30, 10 s): two public-domain portraits (committed once as
  small JPEGs under `scripts/testmedia/`, source and licence noted, e.g. U.S. government official
  portraits) moving across a background along different paths, one leaving the frame for 0.5 s.
  Devops task.

**Real faces (Done-when).** Manual check in `pnpm dev` and an exported file on the owner's own
phone footage (a person walking across a 10-second clip, and a talking head): face stays blurred
throughout without manual fixes, in preview and export. Recorded in the catalogue note.

## 10. Diagrams

```mermaid
sequenceDiagram
  actor U as User
  participant UI as Inspector (FaceBlurRow)
  participant IPC as start_face_blur
  participant Job as face-blur job (below normal)
  participant Eng as engine::analysis_frames
  participant V as vision (YuNet + tracker)
  participant Doc as Document (main thread)
  U->>UI: Blur faces (mode, strength)
  UI->>IPC: startFaceBlur(request)
  IPC->>IPC: checks (clip, track lock, media online, package)
  IPC-->>UI: JobId
  IPC->>Job: start_dedicated(snapshot)
  Job->>Job: load faces-v1.json (cache)
  loop each uncached grid frame
    Job->>Eng: next upright frame (640 long side)
    Eng-->>Job: RgbImage
    Job->>V: detect(frame)
    Job-->>UI: job-progress (detectingFaces)
  end
  Job->>Job: write cache
  Job->>V: track_faces(detections)
  V-->>Job: Vec<RegionTrack> (media time)
  Job->>Doc: edit_when_idle: AddFaceBlurs (region_keyframes inside)
  Doc-->>UI: project-changed (ProjectState)
  Job-->>UI: face-blur-report
  Job-->>UI: job-finished Ok
  U->>UI: Ctrl+Z removes all face rows (one entry)
```

```mermaid
stateDiagram-v2
  [*] --> Idle
  Idle --> Running: Blur faces
  Running --> Idle: report (toast) + jobFinished Ok
  Running --> Idle: Cancel / jobFinished cancelled
  Running --> Idle: jobFinished error (toast)
  Idle --> Disabled: locked track, offline media, other job, multi-select
  Disabled --> Idle: condition cleared
```

## 11. Task breakdown

Ordered; each step is one reviewable commit. `pnpm check` before each.

**backend**
1. **Spike (ADR-0013):** `crates/vision` skeleton with the committed model, `LICENSE`, `SOURCE.md`
   (URL, commit, SHA-256); `tract-onnx` workspace dependency; load + run at 640 x 384 and 640 x 640;
   decode heads + NMS; compare with OpenCV reference values on the fixture; timing; cold build on
   Windows; `cargo deny --all-features check`; manual macOS CI run. Report the outcome (and the
   fallback taken, if any) back before step 2; amend ADR-0013's status to Accepted.
2. `app-core::tracking` (types, `check`, `region_keyframes`) with unit and property tests.
3. `AddFaceBlurs` command + `HistoryLabel::BlurFaces` with tests.
4. `vision::track_faces` with synthetic tests; `FaceDetector` API final.
5. `engine::media::analysis::analysis_frames` + `Product::Faces` with tests; golden
   `privacy-blur-keyframed`.
6. `src-tauri/src/face_blur.rs` (slot, cache file, job, fake-detector tests), `start_face_blur`,
   `JobStage::DetectingFaces`, `FaceBlurReport` event, quit cancels; `pnpm bindings`; tell
   `frontend` the exact contract (§4). Third-party licence entry for YuNet
   (`scripts/gen-licenses.mjs` is devops-owned: hand that line to devops or coordinate).
7. Update `docs/architecture/` (`02-domain-model.md`: tracking types; `05-ipc-contract.md`:
   command/event/stage; `06-media-pipeline.md`: analysis frames + faces cache; `00-repository-and-stack.md`:
   `crates/vision`).

**frontend** (after backend step 6)
8. `faceBlur.ts` store/sync + `FaceBlurRow` in `EffectsSection`, i18n en + pl, history label text,
   Vitest.
9. e2e spec `face-blur` (after devops step 10).

**devops**
10. `generate-testmedia.ps1`: `faces-pan-10s.mp4` from committed public-domain stills; About page /
    third-party licences entry for YuNet (MIT); check the macOS CI job builds `vision`.

**orchestrator / owner**
11. Manual real-footage check (Done-when), catalogue F3.39 → `done` with evidence, version bump.

## 12. Risks

- **tract cannot run the model or is slow** → ADR-0013 fallbacks (2023mar fixed shape; then `ort`
  via an ADR amendment). The spike is first so nothing else is built on an unproven runtime.
- **Missed faces** (profile, occlusion, motion blur): bridged up to 1 s; beyond that the face shows
  for those frames. Mitigations: padding (1.5 x 1.6), `min_score` 0.6 with raw scores cached down
  to 0.3 (a later "more sensitive" option needs no re-analysis), and manual keyframe fixes.
- **False positives** (posters, patterns): dropped if shorter than 0.3 s; otherwise the user
  deletes the row.
- **GPU cost of many instances** at 4K: capped at 8; each blur pass runs at half scale; mosaic skips
  the blur passes.
- **Edits after blurring** (trim from the start, speed change) shift the keys relative to the
  picture; documented in the tooltip; re-run is instant thanks to the cache. A "keyframes follow
  the source" behaviour for all effect keyframes would be a separate, general change.
- **HDR / Dolby Vision** sources go through the filmstrip tone-mapping path; fine for detection,
  but verify on real HLG phone footage.

## 13. Phase 2 (optional, not designed in detail): track any region, follow a track

*Superseded 2026-12-16 by `region-tracking.md` (task 0766), which designs phase 2 in full. The
sketch below is kept as history. Choosing which faces to blur: `region-tracking.md` §14 (task 0775).*

- **Region tracker (F3.38/F3.39 plates):** the user draws a box on the preview (engine-drawn
  handles, as the transform handles, `07-preview-and-render.md`), the same job machinery decodes
  forward from the playhead at full grid rate and tracks the box with a classical tracker in
  `vision` (normalised cross-correlation template matching on a grey pyramid, search window 2x the
  box, template refreshed when the match is strong; lost when the score drops below a threshold).
  Output is the same `RegionTrack`, so `region_keyframes` and a variant of `AddFaceBlurs` (one
  region, any `privacy-blur` style) apply unchanged.
- **Follow a track:** a text/sticker/shape clip's `position` keyframed from a `RegionTrack` of
  another clip. Needs the source-space → canvas mapping of the tracked clip's layer placement
  (crop, fit, transform), evaluated in `app-core` from the same placement maths the preview's
  hit-testing uses, and a command `FollowRegion { follower, tracked_clip, track }`. Effects on the
  tracked clip itself need no mapping (same source space). Separate design when asked.
