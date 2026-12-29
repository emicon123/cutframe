# Design: local cutout (background removal, object cutout, effects that follow a person)

- **Status:** Implemented (task 0930, 2026-12-29). This file is a record, not a spec; the measured numbers are in
  ADR-0018.
- **Date:** 2026-12-27
- **Decision record:** ADR-0018 (models, runtime, spike, derived mattes).
- **Features:** F4.01, F4.02, F4.09. No matte or cutout code exists today, so all three start from zero.
- **Builds on:** `region-tracking.md` (stored regions, box drawing), `compositing.md` (`mask` and
  `chroma-key` packages), `effects.md` §5 (passes), `performance.md` §4 (derived files, render
  cache), `captions.md` (model download, consent).

## Decisions

| Topic | Decision | Rejected (why) |
|---|---|---|
| Background removal | A hidden `single` effect package `cutout`, like `mask` and `chroma-key`. On = the instance exists. Edge options are its parameters, so they are undoable and keyframable with existing code | A cutout clip property with mode and edge options (the starting idea): a second render path and a second keyframe target, rejected for masks in `compositing.md` |
| What is stored besides | `VisualProps.cutout: CutoutSubject`: what the clip's matte shows. `People` is the default and is omitted from JSON; `Object` holds the region and marks | A mode on each effect (outline and background removal of one clip could disagree) |
| Object prompt | The box is a `TrackedRegion` made by the existing tracking job; the cutout refers to it. Brush marks are stored relative to its box, so they move with it | A second tracker run or a second copy of the track |
| Mattes | Files in `DerivedStore`, one per 4 s of media, keyed by content + model + prompt | The project file (ADR-0002 §5); `PreviewCache` (evicts whole folders, no pins); one file per clip (no resume, no reuse after a split) |
| Sampling | Every source frame up to about 30 per second, with the source's own times | A fixed grid (edges would lag behind variable frame rate footage) |
| Flicker | A symmetric filter over 5 frames that averages only where the picture did not change | A recursive (one-sided) average: it lags on motion |
| Matte in the plan | `LayerPlan.matte`, looked up in a `MatteStore` the compositor holds, like `LutStore` | Through `FrameProvider` (every wrapper would have to pass it on); inside `EffectPass` (repeated per instance) |
| Matte missing | Preview: the matte effects are left out and the clip shows whole, with a notice. Export: refused | Rendering without it silently; blocking the preview |
| Starting an analysis | By the user: turning a feature on, or **Prepare cutout** | Automatic runs after every trim or project open (surprising CPU load; can be added in the same job later) |

## 1. Goal and non-goals

**Goal.** Turn on **Remove background** for a clip with a person; or track an object and press **Cut
out**; or add an outline, glow or trail that follows the subject. Preview and export show the same.

**Left out.** Choosing one person among several (use an object cutout); objects on photos; looping
stickers, text, shapes, colour and compound clips as subjects; replacing the background with a picture
(put it on the track below); trails made of earlier picture frames (ours are coloured silhouettes);
edge colour decontamination and matte upsampling guided by the picture; a matte editor; automatic
re-analysis; deleting the downloaded models from the UI; GPU inference; MCP tools (task 0920).

## 2. User flow

**Background removal.** Inspector → **Cutout** section → **Remove background**. If the model is
missing, a consent dialog names its size and source. The switch turns on at once (one undo step) and
the job starts; the clip shows whole until mattes arrive, nearest to the playhead first. Below are the
progress with Cancel, then **Edge**, **Feather** and **Invert**. Switching off removes the effect.
Switching on again is immediate, because the mattes are still there.

**Object.** In the same section: **Subject: People / Object**. *Object* lists the tracked objects of
the clip and offers **Track object** (the 0766 draw mode). Choosing one applies the subject and
background removal in one undo step and starts the job. Rows in *Tracked objects* get a **Cut out**
button that does the same.

**Corrections.** **Keep** and **Remove** brushes arm a stroke on the paused preview. Each stroke is one
undo step and marks the matte as outdated; **Update cutout** runs the job again. Several strokes can
be made first. **Clear marks** removes them. Esc leaves the brush; playback leaves it too.

**Person effects.** The effect library has *Person outline*, *Person glow* and *Person trail*. They
follow the clip's subject and work with or without background removal. Adding one starts the job.

No new shortcuts. Closing the project or quitting cancels the job; finished chunks stay.

## 3. Model (`app-core`)

```rust
// cutout.rs, new
/// What the matte of a clip shows (F4.01, F4.02). Not animatable.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CutoutSubject {
    #[default]
    People,
    Object {
        /// A `TrackedRegion` of kind `Object` of the clip's media.
        region: TrackedRegionId,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        marks: Vec<CutoutMark>,
    },
}

/// One point of a brush stroke. It holds for the whole clip.
pub struct CutoutMark {
    /// In the region's box: (0, 0) its top left, (1, 1) its bottom right; -1..=2 per axis.
    pub at: Vec2,
    pub keep: bool,
}
pub const MAX_CUTOUT_MARKS: usize = 32;
pub const PEOPLE_MODEL: &str = "modnet-fa2fa546";
pub const OBJECT_MODEL: &str = "slimsam77-5850ab45";

// props.rs, VisualProps
    #[serde(default, skip_serializing_if = "CutoutSubject::is_people")]
    pub cutout: CutoutSubject,
```

**Invariants** (`validate.rs`): `Object` only on a clip or freeze frame of a `Video` asset without
`loop_len`; its region exists, has kind `Object` and belongs to that asset; marks finite, in range and at
most 32. People need no check, because without a picture the effects do nothing.

**Commands** (each one history entry; locked tracks fail with `TrackLocked`):

| Command | Label | Does |
|---|---|---|
| `SetCutoutSubject { clip, subject, remove_background: Option<EffectRef> }` | `setCutout` | sets the subject; with an `EffectRef` also adds the `cutout` instance first in the stack if absent. `NothingToEdit` when nothing changes |
| `AddCutoutMarks { clip, at, points, keep }` | `cutoutMarks` | converts source points at timeline time `at` into the region's box (`value_at`) and appends them. `InvalidValue` for a people subject, `at` outside the clip or the region's span, or too many marks |
| `ClearCutoutMarks { clip }` | `cutoutMarks` | removes all marks |
| `AddEffect`, `RemoveEffects`, ... | existing | turn background removal and the person effects on and off |

Changed: `RemoveTrackedRegion` fails with a new `RegionInUse` while a cutout refers to the region (as
`MediaInUse` does). Pasting attributes keeps the target's own subject, like `stabilize`
(`command/attributes.rs`). Pasting a clip whose region is not in the project falls back to `People`.
Split, duplicate, trim and speed changes copy `VisualProps`, so the halves share the subject and mattes.

**Project file.** Schema v25 → **v26**: only additions with defaults, so the step just raises the
number. Fixture `project-v26.json` holds an object cutout with marks and a `cutout` instance.
`docs/architecture/04-persistence-and-lifecycle.md` gets its row.

## 4. Mattes

### 4.1 Keys and coverage (`engine::media::mattes`, new, pure part)

```rust
/// Names a sequence of mattes: BLAKE3 of format version, fingerprint hash, model id and, for an
/// object, the bits of the region's samples and marks.
pub struct MatteKey([u8; 16]);
/// Media time 4 s per chunk; chunk `n` covers `[4n, 4n + 4)` seconds.
pub const CHUNK: Time = Time::from_seconds(4);

/// The chunks the clip draws, `None` when no enabled effect of it needs a matte.
pub fn needed(project: &Project, clip: &Clip, catalog: &EffectCatalog) -> Option<Need>;
pub struct Need { pub key: MatteKey, pub step: Time, pub chunks: Range<i64>, pub range: Range<Time> }
```

`needed` is the only definition of coverage; the job, clip state, pins and export check all use it.
Its range is the used source range plus transition handles and trail history (§6.2) at the clip's
highest speed, inside the media. A freeze frame needs the one chunk at its source time and a photo
chunk 0. Disabled instances, hidden tracks and offline media are the caller's business.

- **Step.** With `d` the source frame duration, every `n`-th frame,
  `n = max(1, floor((1/30 s x min(1, slowest speed)) / d + 0.01))`. The 0.01 makes 59.94 fps count as 60. A
  30 fps source always has `n = 1`, so no speed change invalidates it. A 60 or 120 fps source needs a new
  run when it is first slowed down. The speed is the clip's own: a slowed-down
  compound around it does not count, so there its mattes may change less than 30 times per second.
- **File name.** `DerivedStore` hash = BLAKE3 of key, step and chunk number, 32 hex characters.
- **Relink.** The same content keeps its mattes; other content has another fingerprint, so they are
  missing. The region stays, as today.

### 4.2 Files

New `DerivedKind::Matte` (folder `mattes`, extension `mat`; the extension becomes a function of the
kind in `derived.rs`, which writes `mp4` in several places today). The store's sidecar, atomic commit,
size limit, eviction, free-space check and clean-up are reused. `set_pinned` replaces all pins, so it
becomes per kind: the shell pins the needed chunks of the open project.

A chunk is a header (magic, version, width, height, count), a table (`time: i64`, `offset: u32`,
`len: u32`, `flags: u8`) and one raw-deflate block per frame. `time` is the source frame's time; the
first is the frame on screen at the chunk's start, stored with the chunk's start as its time. Flags: `CUT` (first frame of a new scene) and `EMPTY` (no data, all zero;
also the object is lost). Any frame decodes alone, so scrubbing, reverse and speed curves are lookups.

| Subject | Stored matte | Budget (to be measured) |
|---|---|---|
| People | the inference size, e.g. 672 x 384 | at most 12 KB per frame on average |
| Object | long side 960 | the same |

12 KB per frame is 0.36 MB per second of 30 fps footage, about 215 MB for 10 minutes; the video cache
limit is 20 GB by default. `MatteStore::commit` calls `make_room` before it writes a chunk.

### 4.3 The analysis job

One job at a time (`JobSlot`), below normal priority, on its own thread. `checkpoint` pauses it while
playback, a recording or an export runs. It takes the missing chunks of the requested clips, nearest to
the playhead first, and commits each chunk when it is done; cancelling keeps finished ones.

For each run of adjacent chunks:

1. **Decode** with `source_frames` (each source frame once, upright, HDR tone-mapped) from 2 frames
   before to 2 frames after the run, so a chunk does not depend on which others were made with it.
2. **Infer** on `clamp(logical CPUs / 4, 1, 4)` workers with one single-threaded plan each, through a
   bounded queue; results go back in frame order. `SceneDetector` marks the cuts.
3. **Fill** frames that were not inferred (spike S2; objects §5): linear between the neighbours,
   never across a cut.
4. **Stabilise.** For frame `t` and `k` in `-2..=2`, at each pixel:

   `m'(t) = sum(w_k m(t+k)) / sum(w_k)`, `w_k = g_k exp(-(D_k / s)^2)`, `g = (0.4, 0.8, 1, 0.8, 0.4)`

   `D_k` is the difference of the blurred (3 x 3) luma of frames `t+k` and `t` there; `s = 6/255` to
   start with. Where the picture stands still the matte is averaged, which removes flicker. Where
   something moves the weights vanish and the frame's own matte stays, so nothing lags. The window
   is symmetric, stops at a cut, and is applied to the inferred values, not repeatedly. A pixel whose
   value is far from both neighbours while the picture is still takes their mean first (one bad frame).
5. **Write** the chunk, tell the `MatteStore`, and update the clip states.

The job makes no edit, so undo during it is harmless; chunks for a prompt that was undone are just
unused files. It works on the project snapshot taken at the start.

### 4.4 `MatteStore` (`engine::media::mattes`, runtime part)

A cheap clone shared by the preview, export and render cache, created in `AppState` next to `LutStore`.

```rust
pub enum MatteLookup { Ready(Arc<Matte>), Loading, Missing }
impl MatteStore {
    /// The matte shown at `time`: the last frame at or before it. `between`: mixed with the next one,
    /// except across a cut. `Exact` reads the file here; `BestAvailable` asks the loader thread.
    pub fn frame(&self, need: &MattePlan, time: Time, policy: FetchPolicy) -> MatteLookup;
    pub fn contains(&self, need: &Need) -> bool;   // from an index in memory, no disk access
    /// `then` as seen from `now`, for trails; `None` across a cut.
    pub fn earlier(&self, need: &MattePlan, then: Time, now: Time, policy: FetchPolicy) -> Option<MatteLookup>;
    /// The chunks of `need` without a file: the work of the job.
    pub fn missing(&self, need: &Need) -> Vec<i64>;
    pub fn has(&self, plan: &MattePlan) -> bool;   // what one frame reads
    pub fn attach(&self, files: DerivedStore);     // at start-up and when the cache folder changes
    pub fn refresh(&self);                         // after something else deleted files
    /// Makes room, writes the file and raises the generation.
    pub fn commit(&self, key: MatteKey, step: Time, chunk: Chunk) -> Result<(), StoreError>;
    pub fn insert(&self, key: MatteKey, step: Time, chunk: Arc<Chunk>);  // tests: no file
    pub fn generation(&self) -> u64;
    pub fn set_wake(&self, wake: impl Fn() + Send + Sync + 'static);     // the preview's redraw
}
```

It keeps compressed chunks (LRU, 64 MB) and a few decoded frames. In the second half of a chunk it loads the
next one early, in the first half the one before; that serves both directions without tracking them.
A damaged or deleted file is forgotten (and deleted) when it is read, and the generation is raised. Budget: one lookup at most 1 ms when the chunk is in memory.

## 5. Object mattes: tracker, points and SlimSAM

The track exists before the job starts, so each frame is independent and "both directions" was already
solved by the tracker. Keyframes are 2 per second of media (ADR-0018, spike S5), plus the first frame of
the track and of every scene. For a keyframe:

1. **Crop** a square around the track's box, 1.6 x its long side, from a picture of long side 1920 at
   most, padded where it leaves the picture. The masks are 256 x 256, so they are spent on the object,
   not on the whole picture.
2. **Points,** in three layouts: the box centre only; the centre and four points half way to the corners;
   a cross. The last two also have remove points outside the box. Then the user's marks. An automatic
   point closer than 5 % of the box to a mark of the other kind is dropped. No padding: it changed the
   masks, so the decoder is prepared once per number of points.
3. **Decode** gives three candidates per layout with a predicted IoU. The score is
   `predicted IoU x IoU(bounds of the mask, box) x share of the mask that is fully opaque`; candidates
   below 0.5 before the last factor are out.
4. **Choose** when the next keyframe is known: most of the user's marks first, then the score plus the
   likeness, measured in the box, to the first choices of both neighbouring keyframes of the scene. A
   choice unlike both neighbours while they are alike is a **miss**. Only first choices count, so the
   result does not depend on where a run was cut (`OBJECT_MARGIN`).
5. **Soft edge:** the logits are smoothed over 3 x 3 and ramped, then drawn into the full-picture matte.

**Frames between keyframes** take both neighbours, each moved and scaled by the change of the track's
box since that keyframe, and mix them linearly. So the matte moves at the tracker's rate. Then the
filter of §4.3 runs.

**Lost object.** Misses up to 0.5 s are filled from both sides. Longer gaps, and frames outside the
track's span, are `EMPTY`: the object is not shown, and with **Invert** the picture is whole. The clip
state says so (`gaps`), and the inspector offers to track again from another frame. We do not guess:
a frozen matte over a moving picture looks worse. The tracker is not corrected from SAM masks.

## 6. Render graph

### 6.1 Plan and compositor

```rust
// LayerPlan gains
    /// The matte its effects read; `None` when none of them needs one.
    pub matte: Option<MattePlan>,

pub struct MattePlan {
    pub key: MatteKey,
    pub step: Time,
    /// Media time of the matte of this frame.
    pub time: Time,
    /// The picture is interpolated between two source frames: mix two mattes as well.
    pub between: bool,
    /// Media times of the earlier mattes, newest first (§6.2); empty unless an effect asks.
    pub history: Vec<Time>,
}
```

`build_plan` stays pure: it fills the key from the project and never asks whether the file exists. A pass
that needs a matte is dropped where there is none to have (text, colour, adjustment clips, ...).

The compositor gets `set_mattes(store)`. In `fetch`, for a layer with `matte`:

- current matte: looked up at the **pts of the frame that is drawn**, so a stale frame during scrubbing has
  its own matte; at `time` when `between` is set. For the exact frame the pts is not taken before the start of
  the chunk of `time`: the frame shown there may have started in the chunk before, which may not be needed.
  A stale frame from outside the analysed range counts as loading while the matte for `time` exists,
  so the background does not flash;
- `Ready`: uploaded to a pooled `R8Unorm` array texture (layer 0 now, 1.. history). The matte's identity goes
  into `LayerKey`, so an arriving matte redraws a paused frame;
- `Loading`: counts as a missing layer, so the preview keeps its canvas for the usual 250 ms;
- `Missing`: the passes that need it are skipped and `RenderOutcome.missing_mattes` counts it.
  `OfflineRenderer` with `FailedMedia::Error` returns `RenderError::MatteMissing(clip)`; with `Placeholder`
  (still previews) it draws the clip whole.

### 6.2 Effect packages

The manifest gains one optional object, allowed for `effect` packages only:

```json
"matte": { "history": 0 }
```

`history` is 0 to 6: how many earlier mattes, 0.08 s of timeline apart. Their times come from
`Clip::handle_sample_time`, so speed and reverse are right and a trail does not restart at a split. A
history matte beyond a scene cut or the media's start is empty.

Group 1 gains binding 5, `fx_matte_tex: texture_2d_array<f32>` (one white texel when there is no matte), and
the prelude gains two functions. UV is that of the whole upright source, like `src`:

```wgsl
fn fx_matte(uv: vec2<f32>) -> f32;                  // the matte of this frame, 0..1
fn fx_matte_past(uv: vec2<f32>, n: u32) -> f32;     // n = 1..history; 0 where there is none
```

| Package | Parameters | Passes |
|---|---|---|
| `cutout` (hidden, `single`) | `shift` -1..1 (0), `feather` 0..0.05 (0), `invert` (false) | one: `src x a`; `shift` moves the levels of the matte's soft edge, `feather` averages 12 taps |
| `person-outline` | `colour` (white), `width` 0..0.03 (0.008), `softness` 0..1 (0.2) | half scale: maximum of the matte on 3 rings of 16 taps; full: composite |
| `person-glow` | `colour`, `radius` 0.005..0.15 (0.04), `intensity` 0..2 (0.8) | two quarter-scale blurs of the matte as in `glow`; composite |
| `person-trail` (`history` 6) | `colour`, `length` 1..6 (4), `opacity` 0..1 (0.5) | one: earlier mattes, older ones fainter |

Widths are fractions of the input height, as elsewhere. With `c` the effect's premultiplied colour and
coverage at a pixel, the composites are `src x m + over(c, src) x (1 - m)` (prelude `fx_behind`, which also keeps the soft edge of a cut-out picture opaque): the effect lies **behind the
person and over the background**, and works after `cutout` too, where the background is transparent. With
an inverted cutout the effect still follows the subject.

Effects cannot draw outside the source picture (the manifest's `pad` is parsed but not used by the engine),
so an outline ends at the picture's edge.

### 6.3 Order

| Stage | Relation to the matte |
|---|---|
| Decode, proxy, rotation | the matte covers the upright source, so original and proxy (same frame times) fit alike |
| Frame effects (interpolation, denoise) | before; the matte of an averaged or motion-blurred frame is that of its middle frame |
| Effect stack | here, in source space. Matte packages go to the front: `AddEffect` gets a placement "after the leading `cutout`, `chroma-key` and matte packages", used when no index is given. A matte effect the user moves behind a distorting effect does not follow the distortion |
| Crop, stabilisation, placement, opacity, blend, transitions | after, on the finished picture; each transition side has its own matte |
| Blurred canvas background | shows the main clip after its effects, so without its background, as with chroma key |
| Render cache | the plan (with the key) is part of the segment hash; a segment with a missing matte is not rendered (`Named::collect`). So a new matte never makes a finished segment wrong, and `SegmentMap` needs no matte generation; only the shell's `Inputs` gets one, to analyse again when a job ends |
| Removed objects (task 0940) | painted in before the effects. The matte is made from the source picture without them, so a removal needs no new analysis. If a removed person is in the People matte, `cutout` keeps the filled-in background there |

`frame_cost` adds 1 per layer with a matte.

## 7. IPC

```rust
pub enum CutoutModel { People, Object }
pub struct CutoutModelInfo { pub model: CutoutModel, pub bytes: String, pub downloaded: bool, pub partial_bytes: Option<String> }

pub enum CutoutState {
    /// `gaps`: the object is lost in a part of the clip.
    Ready { gaps: bool },
    /// Not analysed, or only in part. `outdated`: mattes of an earlier prompt or range exist this session.
    Missing { outdated: bool },
    Preparing,
    /// The media is offline or has changed.
    Unavailable,
}
pub struct ClipCutout { pub clip: ClipId, pub state: CutoutState }
pub struct CutoutStates { pub revision: u64, pub clips: Vec<ClipCutout> }   // clips that need a matte only
```

| Command | Notes and errors |
|---|---|
| `listCutoutModels() -> Vec<CutoutModelInfo>` | as `listSpeechModels` |
| `setCutoutSubject(clip, subject, removeBackground: bool)` | `invalidEdit`, `trackLocked`, `unavailable` (package missing) |
| `addCutoutMarks(clip, at, points: Vec<Vec2>, keep)` | `points` in source UV, at most 8; `invalidEdit`, `trackLocked` |
| `clearCutoutMarks(clip)` | same |
| `startCutout(clips: Vec<ClipId>, allowDownload: bool) -> JobId` | an empty list = every clip of the whole project that needs it. Immediate: `busy`, `invalidEdit` (unknown clip, nothing needs a matte), `unavailable` (offline; model missing without `allowDownload`; range over 60 minutes). Job: `cancelled`, `network` (resumes), `modelRejected`, `diskFull`, `cacheFull`, `io`, `unavailable` |
| `getCutoutStates() -> CutoutStates` | after start and reload |

- **Event** `cutout-states-changed` (`CutoutStates`): after an edit that changes a state, on media status
  changes, and at most once a second during the job.
- **Jobs:** `JobKind::Cutout`; stages `downloadingModel` (bytes) and the new `cuttingOut` (frames done / frames).
  A run needing both models downloads both first.
- **Export:** `ExportIssue::CutoutNotReady { clip }`, blocking, one per clip in the range, cover or still time;
  `ExportErrorKind::CutoutMissing` for a file that disappears later (cache cleared during the export).
- **Overlay:** `PreviewOverlay.cutout: Option<{ clip, draft: Vec<Vec2>, keep }>` draws the stored marks and
  the current stroke (green keep, red remove). `PreviewLayout.region` is also filled for this clip, so the UI
  maps the pointer with the existing `uvAt`.
- The effect package view gains `matte: bool`, so the UI knows which effects need an analysis.
- History labels `setCutout` and `cutoutMarks`. Mattes and region samples never cross IPC.

```mermaid
sequenceDiagram
  participant UI
  participant Shell as src-tauri
  participant Job as cutout job
  participant Store as MatteStore / DerivedStore
  participant Comp as compositor
  UI->>Shell: addEffect(cutout) (undoable)
  Shell-->>UI: ProjectState, cutoutStates: missing
  UI->>Shell: startCutout([clip], allowDownload)
  Shell->>Job: snapshot, missing chunks near the playhead first
  loop each 4 s chunk
    Job->>Job: decode, infer, fill, stabilise
    Job->>Store: commit chunk, raise generation
    Store-->>Comp: redraw; lookup by frame pts
  end
  Job-->>UI: jobFinished, cutoutStates: ready
```

## 8. UI

- New `ui/src/features/cutout/`: `cutoutStore.ts` (models, states, job, armed brush), `cutoutActions.ts` (turn on =
  edit, then consent if needed, then `startCutout`), `CutoutConsentDialog.tsx`, `strokePoints.ts` (pure: at most 8
  points evenly along a stroke).
- New `inspector/CutoutSection.tsx`, registered before *Mask*, for video, photo and freeze clips. Edge
  parameters use `PackageSlider`. Subject and brushes need a single selected clip; the switch works on several.
- `TrackedObjectsSection`: **Cut out**; Delete disabled with a tooltip while a cutout uses the object.
- `preview/pointer.ts` and `overlaySync.ts`: a brush mode next to the region mode.
- `library`: adding a package with `matte` also calls `startCutout`. Export dialog: the issue with a **Prepare
  cutouts** button. Job list: the new kind.
- `errors.modelRejected` says "speech model" today; it becomes neutral.

| Key | EN | PL |
|---|---|---|
| `title` | Cutout | Wycinanie |
| `removeBackground` | Remove background | Usuń tło |
| `subject` / `people` / `object` | Subject / People / Object | Co wyciąć / Ludzie / Obiekt |
| `cutOut` | Cut out | Wytnij |
| `edge` / `feather` / `invert` | Edge / Feather / Invert | Krawędź / Wtapianie / Odwróć |
| `keep` / `remove` / `clearMarks` | Keep / Remove / Clear marks | Zachowaj / Usuń / Wyczyść zaznaczenia |
| `brushHint` | Paint over the part in the preview | Zamaluj ten fragment na podglądzie |
| `prepare` / `update` | Prepare cutout / Update cutout | Przygotuj wycięcie / Zaktualizuj wycięcie |
| `running` | Cutting out… | Wycinanie… |
| `missing` | The cutout is not ready, so the whole picture is shown. | Wycięcie nie jest gotowe, więc widać cały obraz. |
| `gaps` | The object is lost in a part of the clip. Track it again from another frame. | W części klipu obiekt został zgubiony. Zacznij śledzenie od innej klatki. |
| `consentTitle` | Download the cutout model? | Pobrać model do wycinania? |
| `consent(size)` | The model ({size}) is downloaded once from Hugging Face. After that everything works offline, on this computer. | Model ({size}) zostanie pobrany raz z serwisu Hugging Face. Potem wszystko działa bez internetu, na tym komputerze. |
| `download` | Download and start | Pobierz i rozpocznij |
| `regionInUse` | Used by a cutout | Używany przez wycięcie |
| `exportNotReady` | The cutout of "{clip}" is not ready | Wycięcie klipu „{clip}" nie jest gotowe |
| `prepareAll` | Prepare cutouts | Przygotuj wycięcia |
| packages | Person outline / Person glow / Person trail | Obrys postaci / Poświata postaci / Smuga postaci |
| history | Cutout / Cutout brush | Wycinanie / Pędzel wycinania |

## 9. Performance, platforms and risks

### 9.1 Budgets

| What | Budget | Measured by |
|---|---|---|
| Inference | ADR-0018 S2, S3, S5 | ignored timing tests in `vision`, release |
| Flicker: mean change of the matte from frame to frame, over pixels whose blurred luma changed by less than 2/255 and that lie within 8 px of the edge | at most 2/255 over 10 s | ignored test on real footage; pure function tested on synthetic data |
| Lag: distance between the edge of a matte and its unfiltered one on a moving shape | at most 1 matte pixel | synthetic unit test |
| Preview 1080p30, one clip with `cutout` and `person-outline` | no dropped frames on a mid-range iGPU | the preview's late-frame log |
| Matte lookup and upload | at most 1 ms and 1 ms | step times |

macOS: the same code, with no `cfg`. The manual macOS CI job is the gate before a release; inference speed on
Apple Silicon is not known. The task's code has no macOS-only part, so no run is needed before each push.

### 9.2 Risks

| Risk | Answer |
|---|---|
| tract cannot run a model or is too slow | the ordered fallbacks of ADR-0018; steps 1 to 5 of §11 are useful with any model |
| Points from a box select a part of the object only | brush marks; candidate choice by box fit; S6 decides early |
| A halo of old background on hair | `shift`; better edges are a later task |
| A long clip takes many minutes | nearest chunk first, resumable, pauses for playback and export |
| Clearing the preview cache deletes mattes | the dialog text says so; states turn `missing` |
| Matte times differ from frame times (broken timestamps) | "last at or before" on both sides; tested with a variable frame rate fixture |

## 10. Test plan

**Automatic:** `app-core`: command, undo and property tests, invariants, migration fixture, region in use, paste.
`engine`: `needed` (split, reverse, curve, transition, freeze, photo), chunk round trip and damaged files, pins,
store policies, plan snapshots, manifest parsing, golden frames with an inserted synthetic matte. `vision`: filter,
fill and point selection on synthetic data, and models when `CUTFRAME_TEST_MODELS` names their folder (skipped
with a reason otherwise). `src-tauri`: the job with a fake model (order, resume, cancel, errors) and download checks.
`ui`: Vitest for section, consent, strokes, states and export issue.

| "Done when" line | Evidence | Real footage |
|---|---|---|
| Talking head, background removed in preview and export, stable for 10 s | flicker test and exported file on `people/talking-1080p-ccbysa.webm`; golden: preview plan equals export plan | **Yes.** Also HEVC/HDR phone footage from the owner's camera with a busy background, by eye |
| A custom cutout follows an object without manual keyframes | synthetic moving shape with a fake model; then five objects by hand, one leaving the picture | **Yes**, an object that moves and turns |
| Outline or glow follows the person across cuts inside a clip | golden: matte times across a scene cut, a split, a speed change; `faces/23381-720.mp4` or an edited recording by eye | **Yes**, one clip with hard cuts |
| Everything works in `pnpm dev` and has tests | the above, plus an e2e spec: turn on, state, undo, export refused then allowed. It uses the fake model of the e2e build | no |
| Catalog rows updated | F4.01, F4.02, F4.09 with evidence, partial rows say what is missing | no |
| `pnpm check`, bindings | gate | no |
| Rules, offline | download only in `ModelStore::download` with consent; manual run with the network off | no |

## 11. Implementation order

"Spike" = needs the result of ADR-0018's spike. Steps on the same line of **Parallel** touch different files.

| # | Agent | Step | Needs | Spike |
|---|---|---|---|---|
| 0 | backend | Spike: S1 to S6, numbers into ADR-0018, status Accepted or a fallback | | is it |
| 1 | backend | `app-core`: `cutout.rs`, commands, validation, v26, `matte` in the manifest, `AddEffect` placement | | no |
| 2 | backend | `engine::media`: `DerivedKind::Matte`, pins per kind, chunk format, `needed`, `MatteStore` | 1 | no |
| 3 | backend | `engine::render`: plan, compositor, `fx` binding, packages `cutout`, `person-*`, goldens, library strips (`effect_previews.rs` needs a synthetic matte), render cache | 1, 2 | no |
| 4 | backend | `src-tauri/models.rs`: `ModelStore` moved out of `captions.rs`, no change in behaviour | | no |
| 5 | backend | `vision/matte/filter.rs`: stabilise, fill, flicker metric | | no |
| 6 | backend | `vision/matte/people.rs`: the people model, worker pool | 0, 5 | **yes** |
| 7 | backend | `src-tauri/cutout.rs`: job, states, IPC, export issue and error, bindings. With a fake model it does not wait for 6 | 2, 3, 4, 5 | no |
| 8 | frontend | Section, consent, states, export dialog, library, strings | 7 | no |
| 9 | backend | `vision/matte/object.rs`: points, decoding, keyframes, lost parts; overlay marks | 0, 5, 7 | **yes** |
| 10 | frontend | Subject choice, brushes, **Cut out** on tracked objects | 7, 8 | no |
| 11 | backend, devops | Licence entries, real-footage tests, e2e spec, catalog, architecture docs, macOS CI run | all | yes |

**Parallel:** 0, 1, 4, 5 · then 2 with 6 · then 3 · then 7 · then 8 with 9 · then 10. Steps 1 to 8 with 6 deliver F4.01 and
F4.09; 9 and 10 add F4.02 and can ship later. Each step that changes behaviour updates its topic file in
`docs/architecture/` (02, 03, 04, 05, 06, 07, 08).
