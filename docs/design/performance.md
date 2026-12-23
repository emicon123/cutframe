# Design: proxies, render cache, job queue and budgets

- **Status:** Proposed (task 0700). After implementation this file is a record, not a spec.
- **Date:** 2026-12-22
- **Features:** F3.46 (proxies), F3.47 (render cache), F3.48 (job queue), F3.49 (long timelines),
  F3.50 (memory and GPU budgets).
- **Builds on:** `media-import.md` §5–6 (fingerprint, preview cache, job manager), `render-graph.md`
  §5–6, §13 (readers, caches, measurements), `playback.md` (transport, lookahead), `export.md` §4
  (encoder chain, run loop), `preferences.md` §4 (cache root, schema steps), `captions.md`,
  `face-tracking.md`, `region-tracking.md` (long analysis jobs).
- **Decision records:** no new ADR. The derived files are disposable caches (ADR-0002 already keeps
  proxies out of the project file), both are drawn by the one render graph (rule 3), and long work
  stays `JobId` jobs (ADR-0003, ADR-0004). No project-file change; preferences go to v6.

## Decisions

| Topic | Decision | Rejected (why) |
|---|---|---|
| Job queue | Extend `JobManager`: a `JobKind` with a fixed policy per kind, a third lane for derived files, a dedupe key, a list, and `checkpoint()` for yielding mid-task | A second scheduler (two places to pause and cancel); user-editable priorities (nobody needs them) |
| Long analysis jobs | Transcription, face and object jobs keep **their own thread**, but through the scheduler (`start_long`). Their IPC and `busy` errors do not change | Running them on the 1–3 pool workers (one transcription would block imports and thumbnails for minutes) |
| Proxy format | H.264 8-bit NV12 in MP4, long side ≤ 1920, GOP 10, no B-frames, no audio, made with the export encoder chain | ProRes/DNxHR/MJPEG (5–10x the disk, no hardware decode); HEVC (it is the slow codec we are avoiding; no software encoder) |
| Proxy pixels | Same Y'CbCr matrix, range and transfer as the source, stored orientation, exact timestamps. **The plan and `ConvertParams` still come from the original's stream info** | Tone-mapped upright SDR proxies (a second colour path; preview and export would differ) |
| Original vs. proxy | Only `ReaderPool::for_preview` can receive derived files; `ReaderPool::new` has no way to | A `use_proxies` flag on shared options (one wrong default exports a proxy) |
| Toggle | Preferences `useProxies` and `autoProxies` (both on), quick toggle in the preview quality menu | A project setting (it depends on the PC, not the project; would dirty the file) |
| Zoom past proxy resolution | Keep using the proxy; a "Proxy" badge says so | Switching to the original by zoom (a stall and a visible jump in the middle of a zoom animation) |
| Render cache unit | Segments of up to 5 s cut from runs of heavy frames, named by a hash of **what is drawn** | Dependency tracking of edits (every new feature would have to remember to invalidate) |
| Cached frames are shown | Only while playing forwards. Paused, scrubbing, compare and stills are always live | Showing them when paused (8-bit 4:2:0 at ≤ 1080p; the user judges detail when paused) |
| Budgets | A pure function from adapter and memory readings to limits; four fixed steps of degradation | A dynamic controller with feedback (hard to test, oscillates) |
| 4K P010 convert, offline 1080p | Try `textureGather` (same arithmetic); otherwise accept both misses (§6) | Hardware filtering (changes pixels, and still misses at 2.36 ms) |

## 1. Goal and non-goals

**Goal.** 4K HEVC phone footage scrubs and plays smoothly on an integrated GPU without the user
doing anything; heavy effect stacks play smoothly after a short idle moment; background work is
visible, cancellable and never disturbs playback or an export; an hour-long project edits like a
short one.

**Non-goals.** Proxies that travel with the project; working without the originals; choice of proxy
codec or size; caching for export ("smart render"); caching audio; pausing single jobs or reordering
them; proxies for images, GIF/WebP, alpha or RGB video; project patches over IPC (needs an ADR, §5).

## 2. User flow

1. Import 4K footage. Posters appear as today; the jobs button in the top bar shows
   "Making proxy: clip.mov". Editing works at once with the originals. When a proxy is ready the
   preview switches to it at the next lookup. No undo step, the project does not become dirty.
2. The preview quality menu has **Use proxies**. While at least one visible clip is drawn from a
   proxy, the preview toolbar shows a "Proxy" badge (in the DOM toolbar, never over the picture).
3. Media item context menu: **Make proxy** / **Remove proxy**. A media tile shows a small "P" when
   its proxy is ready.
4. A thin strip under the timeline ruler marks heavy parts: orange = heavy, not rendered; blue =
   being rendered; green = ready. Parts that are not heavy have no strip. Timeline menu: **Render
   preview**, **Delete rendered preview**. No shortcut in the first version.
5. Jobs button → popover with one row per job: label, subject, progress, state, Cancel.
6. Preferences → Cache: size limit for proxies and rendered previews, "Make proxies for heavy
   media automatically", "Render heavy parts when idle".

## 3. Job queue (F3.48) — `src-tauri/src/jobs.rs`

### 3.1 Types

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum JobKind {
    Import, MediaCheck, Previews, Relink, ExtractAudio, Voiceover, Loudness,
    Transcription, FaceBlur, ObjectTracking, Export, EncoderProbe, Proxy, RenderCache,
}

enum Lane {
    /// The existing pool: short tasks, interactive queue before background queue.
    Pool,
    /// An own thread, started by the scheduler when the kind is below `limit`.
    Own { limit: usize },
    /// One thread shared by `Proxy` and `RenderCache`: at most one of them runs at a time.
    Derived,
}

struct KindPolicy { lane: Lane, thread: ThreadPriority, yields: bool, listed: bool }
impl JobKind { const fn policy(self) -> KindPolicy { /* table 3.2 */ } }

pub struct JobRequest {
    pub kind: JobKind,
    pub stage: JobStage,
    /// Data for the list, e.g. the media name or the output file name. Never UI text.
    pub subject: Option<String>,
    /// A live job of the same kind and key is returned instead of starting another.
    pub key: Option<String>,
    /// Pool: which queue. Derived: `Interactive` (asked for by the user) goes first.
    pub priority: Priority,
}

impl JobManager {
    pub fn start(&self, request: JobRequest, first: impl FnOnce(JobContext) + Send + 'static) -> JobId;
    /// Replaces `start_dedicated`; `Own` and `Derived` lanes. Queued when the lane is full.
    pub fn start_long(&self, request: JobRequest, body: impl FnOnce(JobContext) + Send + 'static) -> JobId;
    pub fn hold(&self, reason: HoldReason, held: bool);
    pub fn list(&self) -> JobList;
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum HoldReason { Playback, Export, Recording, Activity, MemoryPressure }

impl JobContext {
    /// Returns at once when nothing holds background work or the kind does not yield. Otherwise
    /// blocks until released (state `paused` in the list). `Err` when the job was cancelled.
    pub fn checkpoint(&self) -> Result<(), Cancelled>;
}
```

`pause_background(bool)` stays as `hold(HoldReason::Playback, …)`, so its callers and tests do not
change. Panic safety (`internal` result), the 10 Hz progress ticker, the 64 kept results, `status`
and `wait` stay as they are.

### 3.2 Policy

| Kind | Lane | Yields | Listed | Notes |
|---|---|---|---|---|
| Import, Relink, ExtractAudio, Voiceover | Pool, interactive | no | yes | as today |
| Loudness | Pool, interactive | no | yes | latest wins, as today (`LoudnessSlot`) |
| MediaCheck, Previews | Pool, background | between tasks (today) | Previews only | as today |
| Transcription, FaceBlur, ObjectTracking | Own, limit 1 each | no | yes | the user waits for them; the slots still return `busy` before anything is queued |
| Export | Own, limit 1 | throttles itself (today) | yes | sets `HoldReason::Export` while video is encoded |
| EncoderProbe | Own, limit 1 | no | no | |
| Proxy, RenderCache | Derived | yes | yes | below-normal threads |

- Order in the derived lane: user-requested before automatic, proxies before render cache, then FIFO.
- `Activity` is held for 1 s after every edit, seek or gesture step (one timestamp, no timer per
  event). `Recording` is held during a voiceover take. Transcription and tracking do not hold the
  derived lane; both sides already run below normal priority.
- A cancelled job that never started finishes at once with `cancelled`.
- The slots of captions, face blur and tracking keep registering the job under their lock. A slot is
  freed exactly where it is freed today.

**As built (B1).** Details the code decided:

- Holds act on the derived lane. The pool's background queue still waits for `Playback` only, as
  before: every import is an edit, so `Activity` would delay each new thumbnail by 1 s. While
  playback holds it, a started `previews` job is listed as `paused`.
- A hold also keeps the derived lane from *starting* a job; the job stays `queued`.
- `Export` is held for the whole video export after the encoder probe, not only while encoding:
  opening the encoder competes for the same hardware. Audio and still exports hold nothing.
- Still exports run on the pool (kind `export`), so a still does not wait for a running export.
- Only own and derived jobs finish at once when cancelled before they start. A queued pool job
  finishes when its first task runs, as before.
- A job that never ran must free its slot too, so the four slots became one `JobSlot` whose
  `SlotToken` is owned by the job body.
- A cancelled job is not "live" for the dedupe key. A user request that hits a queued automatic job
  moves it to the front.
- `start_long` has no thread name: it comes from the kind. A body that returns without finishing
  its job fails it with `internal`.
- `JobManager::shutdown` runs when the main window is destroyed.

### 3.3 IPC

```rust
/// Jobs in start order, finished ones left out.
#[tauri::command] pub fn list_jobs(state: State<'_, AppState>) -> JobList;

pub struct JobList { pub revision: u32, pub jobs: Vec<JobSummary> }
pub struct JobSummary {
    pub id: JobId, pub kind: JobKind, pub stage: JobStage,
    pub state: JobState,            // queued | running | paused
    pub progress: Option<f32>, pub subject: Option<String>,
}
/// Event `jobs-changed`: the whole list, when a job is added, removed or changes state or stage.
/// Coalesced by the 10 Hz ticker. Progress keeps coming as `job-progress`.
pub struct JobsChanged(pub JobList);
```

`cancel_job`, `job-progress` and `job-finished` do not change. New `JobStage` keys: `makingProxy`,
`renderingPreview`. The UI ignores a list with an older `revision`.

## 4. Derived video files

### 4.1 Store — new `crates/engine/src/media/derived.rs`

```
<cache root>/video/v1/proxies/<source hash>.mp4 + .json
<cache root>/video/v1/render/<segment hash>.mp4 + .json
```

```rust
pub enum DerivedKind { Proxy, Render }
pub struct DerivedStore { /* root, limit, pinned hashes */ }
pub struct DerivedMeta {            // the .json sidecar
    pub version: u32,
    pub bytes: u64,                 // length of the .mp4
    pub start: Time,                // proxy: media time of its first frame; render: 0
    pub width: u32, pub height: u32, pub frames: u32,
}
impl DerivedStore {
    pub fn get(&self, kind: DerivedKind, hash: &str) -> Option<DerivedFile>; // validates, touches mtime
    pub fn begin(&self, kind: DerivedKind, hash: &str) -> io::Result<PartialFile>; // drop deletes it
    pub fn remove(&self, kind: DerivedKind, hash: &str) -> io::Result<()>;
    pub fn evict(&self, incoming: u64) -> io::Result<u64>;
    // As built (B2), also: open, clean_up, set_limit, set_pinned, clear, used_bytes, and
    pub fn make_room(&self, incoming: u64) -> Result<(), StoreError>; // evict + limit + free space
}
impl PartialFile {
    pub fn commit(self, start: Time, size: (u32, u32), frames: u32) -> Result<DerivedFile, StoreError>;
}
```

- **Commit:** write `<hash>.mp4.tmp`, close, rename, then write the sidecar by temp file + rename.
  The sidecar is the commit marker. A file is valid only if the sidecar parses, its version matches
  and the `.mp4` length equals `bytes`; anything else is deleted. Stale `.tmp` files are deleted at
  startup (housekeeping, with old version folders).
- **Limit:** preference `videoCacheLimitGb` (default 20, range 5..=500), shared by both kinds;
  posters and waveforms keep their own 2 GiB. Eviction is LRU by sidecar mtime and skips **pinned**
  hashes: everything in the current `PreviewSources` (§4.3). If only pinned files are left,
  automatic work stops and a manual request fails with the new error `cacheFull`.
- **Disk full:** a job starts only when `free_space` ≥ the estimate + 2 GiB. A failed write deletes
  the partial file, fails the job with the new error `diskFull` and stops automatic derived work for
  the session.
- **Clear cache** cancels derived jobs, publishes empty `PreviewSources`, waits up to 2 s for the
  preview to close the files, then deletes. Automatic proxies are not remade until the next open or
  import, otherwise clearing would refill the disk immediately. Changing the cache folder does the
  same, without deleting.

### 4.2 Proxies (F3.46) — new `crates/engine/src/media/proxy.rs`

```rust
pub enum Eligibility { No, Allowed, Heavy }
pub fn eligibility(info: &MediaInfo) -> Eligibility;   // pure
pub fn estimated_bytes(info: &MediaInfo) -> u64;       // pure
pub fn make_proxy(asset: &MediaAsset, encoders: &[EncoderCandidate], out: PartialFile,
                  obs: &dyn ProxyObserver) -> Result<DerivedFile, ProxyError>;
```

- **Eligible:** a video stream with a Y'CbCr matrix and no alpha. Images, animations, RGB and alpha
  video are `No`.
- **Heavy (automatic):** more than 1920 × 1088 coded pixels, or HEVC, AV1 or VP9 above 60 fps.
  Automatic generation runs after import and after open, media used on the timeline first. It skips
  a file whose estimate exceeds a quarter of the limit and one the user cancelled or removed this
  session.
- **Key:** the existing content fingerprint (`media/fingerprint.rs`). The format version is the `v1`
  folder. Relinking to the same content keeps the proxy; changed content has another hash and
  misses. Media with status `changed` or `offline` never uses a proxy, so an offline file still looks
  offline.
- **Picture:** decoded in software (threads `clamp(cores / 2, 2, 8)`), scaled with `swscale` to
  8-bit 4:2:0 with **the same matrix and range on both sides**, ordered dither from 10 bits, stored
  orientation. Long side ≤ 1920, never upscaled, even size. Pixel aspect and rotation come from the
  original's info, so nothing is baked in.
- **Encoder:** `open_encoder` with the session's `ProbeReport` H.264 candidates (Windows ends with
  Microsoft's software encoder, macOS with Apple's), so it is LGPL and has a software fallback.
  `EncoderSettings` gains `b_frames: BFrames { Auto, None }` and `color: ColorTags`; export passes
  today's values. Bitrate = 16 Mb/s × (pixels / 1080p) × (fps / 30)^0.75, clamped to 4..=60 Mb/s:
  about 2 MB per second of 1080p30.
- **Time:** every source frame, none added or dropped, so VFR and high frame rates survive. The
  encoder is fed `pts = n`; without B-frames packet *n* is frame *n*, and the muxer writes that
  frame's real pts minus the first frame's, in the source time base. The reader opens the proxy with
  `origin = -start`, so media times equal the original's. A test compares both lists (§8).
- **Audio** is not in the file. The audio engine keeps opening `asset.path`.
- `Muxer` gets `create_video_only` (its audio track becomes optional) and `write_video_at(packet,
  pts, duration)`.
- **As built (B3):** the encoder runs with its `Safe` option set (no multipass or look-ahead), which
  is enough for a preview copy; a failing candidate is replaced by the next one from the first frame.
  The scaler is an area filter on up to 4 slice threads. Tags that not every encoder can write are
  left unspecified and BT.601's transfer is written as BT.709's (the same curve): nothing reads the
  tags of a proxy, because the preview uses the original's stream info.
- The job calls `checkpoint()` per frame. Target: at least realtime for 4K30 on the reference laptop.

### 4.3 How the preview gets them, and why nothing else can

```rust
// crates/engine/src/media/readers/sources.rs
#[derive(Default)]
pub struct PreviewSources {
    pub proxies: HashMap<String /* source hash */, DerivedFile>,   // empty when `useProxies` is off
    pub segments: Option<SegmentMap>,                              // §4.4
}

impl ReaderPool {
    pub fn new(gpu, options, events) -> Self;                      // unchanged: originals only
    pub fn for_preview(gpu, options, sources: Arc<ArcSwap<PreviewSources>>, events) -> Self;
}
```

- `for_preview` is called in one place, `Scene::new` (`preview.rs`). `OfflineRenderer`, and with it
  video export, stills, covers, colour sampling, golden frames and MCP frames, calls `new`. There is
  no setter and `OfflineOptions` has no field for it. Analysis (faces, tracking, loudness,
  transcription) opens `asset.path` itself.
- `Binding` gets a `file: BindingFile { Original, Proxy }`. For a proxy only `path`, `origin` and
  the `source` id change (and, found in B4, the stream index, 0 in a proxy, and the coded size that
  picks the decode path); `video` stays the original's info, which feeds `ConvertParams`. The bit
  depth already comes from the decoded frame (`convert.rs`), so an 8-bit proxy of a 10-bit source is
  read correctly.
- `PathMemory` (hardware → software fallback) is keyed by `Binding::source`, not `MediaId`: a proxy
  must not inherit the original's failed path.
- When the sources change, the pool rebinds and closes readers whose `source` changed, exactly as
  `set_project` does for a relink today. The last canvas stays until the new frame arrives.
- A proxy that fails to open or decode is reported as `ReaderEvent::DerivedFailed(hash)`. The pool
  binds the original again and the shell deletes the file; there is no placeholder and no retry this
  session. As built, a hash may be tried again once sources without it were published, so a proxy
  that was deleted and made again works.
- The shell publishes with `PreviewHandle::set_sources`, which also wakes a hidden preview: readers of
  files that are gone close without waiting for a frame (`ReaderPool::refresh_sources`). The badge
  comes from `PreviewSetup::on_proxy_layers`, failures from `on_derived_failed`.

### 4.4 Render cache (F3.47) — new `crates/engine/src/render/segments.rs`

```rust
pub fn frame_cost(plan: &RenderPlan) -> u32;                      // pure
pub struct Segment { pub hash: String, pub first_frame: i64, pub frames: u32 }
pub fn segments(project: &Project, ctx: &PlanContext, threshold: u32,
                cancelled: &dyn Fn() -> bool) -> Vec<Segment>;
pub struct SegmentMap { pub project: Arc<Project>, pub ready: Vec<(Segment, DerivedFile)> }
```

- **Cost of a frame:** video layer 2 (4 above 1080p without a proxy), image, text or shape 1, effect
  pass 1 (each pass of a multi-pass package), adjustment layer 2 + its passes, blend other than
  normal 2, blurred background 3, transition 3, compound = its own plan + 1. **Heavy** when the cost
  reaches the threshold for the adapter: software 6, integrated 10, discrete 24 (§6.1). The weights
  are constants, checked against GPU timings in B7 (§8). No measured timing goes in, so
  the strip is the same on every run.
- **Segments:** each maximal run of heavy frames, cut every 5 s from its start. Runs shorter than
  0.5 s are ignored.
- **Hash:** BLAKE3 (first 16 bytes, hex) over the cache version, app version, project frame rate,
  output size, and for each frame the `Debug` text of its `RenderPlan` without `frame` and `time`
  (streamed into the hasher), then the content hashes of the media used, the content of the LUTs
  used and, if there is text, the font library's family list. Plans are plain data with everything
  already evaluated (keyframes, speed curves, compounds, transitions, effect versions), so any
  visible change misses, and undo, redo or moving the whole run hits again.
- **Contents:** rendered from **originals** by the export run loop, so by the same graph and the same
  `Nv12Pass`. `ExportRequest` gains `output_kind: OutputKind { Delivery, PreviewSegment }`; a segment
  has no audio, cover, faststart or keep-awake, and calls the observer's new `checkpoint()` per frame.
  Size: the canvas fitted into a 1920 long side, whatever the preview's quality or window. H.264, GOP
  10, no B-frames, 24 Mb/s at 1080p30 scaled as in §4.2.
- **When:** the analysis runs as part of a `RenderCache` job 1 s after the last edit, on the
  `Arc<Project>` the preview shows (inside an open compound: that compound's timeline). Missing
  segments are rendered nearest to the playhead first. A newer snapshot cancels the job. Automatic
  work stops when this project's segments would exceed half the limit. Segments that use offline or
  changed media are left out. **Render preview** does the same at user priority, also when
  `autoRenderCache` is off.
- **Playback:** `Scene::compose` checks `SegmentMap` when the transport plays forwards, the target is
  the timeline, compare is off and `Arc::ptr_eq(&map.project, project)`. That identity check is the
  staleness guard: after an edit the live graph is used until the analysis has run again. On a hit
  it composites a one-layer plan: a full-canvas video layer whose media id is the first 16 bytes of
  the segment hash, with BT.709 limited SDR stream info, through the same compositor and reader pool.
  The live plan is still built and stored in `canvas.plan`, because hit-testing and the overlay need
  it. If the segment's frame is late, that frame is drawn live.
- **Lookahead:** `prime` the segment's reader 1.5 s ahead, and near its end the readers of the live
  clips after it, or leaving a segment would stall.
- LUT or font changes clear the map at once and start a new analysis.
- **As built (B7), where it differs or adds:**
  - Segments are shown at 1x and 2x only; 4x and 8x decode keyframes only and are drawn live.
  - Identical pictures share one hash and one file. The hash contains clip ids, so undo and moving
    hit, but a copied clip misses.
  - `SegmentMap` also names the LUT and font generations it was made with.
  - Preroll waits (within its usual timeout) for a segment under the playhead, or a heavy section
    would start with frames drawn live. Idle readers are closed on another thread: waiting for a 4K
    hardware decoder to stop held up the frame 5 s into a segment.
  - A segment is rendered with up to 8 readers (export: 4). With 4, a section of five 4K layers sought
    for every frame and rendered at under 2 fps.
  - An automatic job is absent from the job list until it renders something. After the user cancels
    or clears it, automatic work waits for an import, another project or **Render preview**.
  - Memory pressure holds the derived lane (§6).
  - `projectRevision` of the view also follows revisions that change nothing visible (a cancelled
    gesture, a media status, a compound opened and closed).

```mermaid
sequenceDiagram
  participant UI
  participant Shell as src-tauri (AppState, JobManager)
  participant Job as derived lane
  participant Prev as preview thread
  UI->>Shell: edit command
  Shell->>Prev: new Arc of Project (map no longer matches: live graph)
  Shell->>Job: RenderCache job after 1 s without edits
  Job->>Job: costs, segments, hashes; look up the store
  Job-->>UI: render-cache-changed (needed / ready)
  loop missing segments, nearest first
    Job->>Job: render originals, checkpoint() per frame
    Job->>Prev: PreviewSources with the new segment
    Job-->>UI: render-cache-changed (ready)
  end
  UI->>Prev: play
  Prev->>Prev: heavy frame: draw the segment, else the live plan
```

### 4.5 IPC

New module `src-tauri/src/derived.rs` (owns the store, automatic rules, publishing of
`PreviewSources`); commands in `ipc/commands.rs`.

```rust
#[tauri::command] pub fn generate_proxies(state, media: Vec<MediaId>) -> Result<Vec<JobId>, IpcError>;
#[tauri::command] pub fn remove_proxies(state, media: Vec<MediaId>) -> Result<(), IpcError>;
#[tauri::command] pub fn get_proxy_states(state) -> ProxyStates;
#[tauri::command] pub fn render_preview_cache(state) -> Result<JobId, IpcError>;
#[tauri::command] pub async fn clear_preview_cache(state) -> Result<(), IpcError>; // this project's segments
#[tauri::command] pub fn get_render_cache(state) -> RenderCacheView;

pub struct ProxyStates { pub revision: u32, pub media: Vec<MediaProxy> }
pub struct MediaProxy { pub id: MediaId, pub state: ProxyState }
pub enum ProxyState { NotEligible, None, Queued, Generating, Ready, Failed }

pub struct RenderCacheView {
    pub project_revision: u64,          // the `ProjectState::revision` it was computed for
    pub ranges: Vec<RenderCacheRange>,  // merged neighbours, in time order
}
pub struct RenderCacheRange { pub start: Time, pub end: Time, pub state: RenderCacheState }
pub enum RenderCacheState { Needed, Rendering, Ready }
```

- Events `proxy-states-changed` (`ProxyStates`) and `render-cache-changed` (`RenderCacheView`), sent
  on change, at most 10 per second.
- Errors: `invalidEdit` (unknown id, not eligible), `unavailable` (no GPU or encoder), and the new
  `diskFull` and `cacheFull`. Proxy state is not in `MediaView`: it would resend the whole project
  for something that is not model data.
- **As built (B5).** `remove_proxies` is async (it waits until the preview closed the file). The badge
  is a third event, `proxy-layers-changed` (`u32`), not part of `ProxyStates`: it comes from the
  render thread. `proxy-states-changed` is not throttled; it is sent only when a state changed, and
  bursts of project changes are merged. Offline and changed media is `notEligible`. Automatic proxies
  also need `useProxies`, and start whenever heavy media without one appears (redo, back online,
  a toggle turned on), not only after import and open. The first proxy job starts the encoder probe.
- **Preferences v6:** `useProxies: bool = true`, `autoProxies: bool = true`,
  `autoRenderCache: bool = true`, `videoCacheLimitGb: u32 = 20`; migration step v5 → v6 with
  fixtures. The quick toggle goes through `setPreferences`.

## 5. Long timelines (F3.49)

**Benchmark** `crates/app-core/src/testing/long_project.rs` generates 1 h, 500 clips (300 main, 100
overlay, 60 titles, 40 audio, with transitions, keyframes and effects) and a 1,000-clip variant. An
ignored release test in `src-tauri/src/bench.rs` prints a table, in under a minute:
`cargo test --release -p cutframe long_timeline -- --ignored --nocapture`.

| Measured | Target |
|---|---|
| Edit command incl. undo entry (split, trim, move, ripple delete in the middle), p95 | ≤ 1 ms |
| Command + `ProjectState` build + JSON, p95 (ADR-0003 §6) | ≤ 4 ms |
| `ProjectState` JSON at 1,000 clips | ≤ 1 MB |
| `build_plan` at 100 random times, p95 | ≤ 0.1 ms |
| Segment analysis of the whole hour (background) | ≤ 2 s |
| `drawTimeline` at 500 clips, zoomed in and whole project (Vitest with a stub context; e2e hook on the real canvas) | ≤ 4 ms / ≤ 8 ms |

To open the same project in the app (its media is offline), write it to a file:
`CUTFRAME_LONG_PROJECT_OUT=<path>.cutframe cargo test -p app-core write_long_project -- --ignored`,
with `CUTFRAME_LONG_PROJECT_CLIPS=1000` for the variant.

**Measured** (2026-12-22, release, the development PC with its usual programs open, no build
running; p95 in ms, range of three runs of each build, taken in turns). *Before* is the plain `Clip`,
*after* the shared one described below:

| | 500 clips, before | 500, after | 1,000 clips, before | 1,000, after |
|---|---|---|---|---|
| Split | 1.08–1.20 | 0.32–0.37 | 1.91–2.14 | 0.73–0.84 |
| Trim | 1.02–1.06 | 0.39–0.53 | 1.85–2.76 | 0.82–1.14 |
| Move | 1.04–1.18 | 0.39–0.48 | 2.13–2.61 | 0.96–1.67 |
| Ripple delete | 1.13–1.30 | 0.30–0.43 | 1.80–2.19 | 1.04–1.33 |
| Undo, all kinds | 0.35–0.57 | 0.04–0.07 | 0.65–1.15 | 0.08–0.13 |
| Command + state + JSON, all kinds and gesture steps | 2.10–3.44 | 1.91–3.50 | 4.21–7.91 | 4.00–6.49 |
| History of 500 trims | 256 MB | 5 MB | 512 MB | 9 MB |

`ProjectState` JSON is 528 kB and 1,040 kB; `build_plan` stays below 0.03 ms.

500 clips meet every target. At 1,000 clips the medians of the commands are 0.4–0.9 ms, but the p95
of trim, move and ripple delete still passes 1 ms in some runs, and state and JSON still miss 4 ms at
p95 (medians 2.6–4.1 ms): building the state is 0.6–0.8 ms and the JSON 1.4–1.6 ms, and the
sharing does not touch either. 94 % of the JSON is clips (about 980 bytes each). History entries
are 13 kB (1.3 %), and the history panel shows them, so step 4 below would gain nothing and is dropped.

**Shared clips.** Every command copies the project twice (the draft of `Document`, then the
command's own next state) and most keep the old tracks for undo. A `Clip` is therefore its `start`
plus an `Arc` of all its other fields, copied on the first write
([02 §3](../architecture/02-domain-model.md)). Sharing whole clip lists would not help, because an
edit changes the list it works on. Sharing whole clips would leave about half of the memory: a trim
on the magnetic main track moves every later clip, and the overlays and sounds with them. With
`start` outside, a move copies nothing. The second copy per command stays: it is now 16 bytes per
clip plus the media list, and it is what keeps a failing command from changing the project.
`crates/app-core/tests/history_memory.rs` measures the history and fails when it grows:
`cargo test -p app-core --features test-support --test history_memory -- --nocapture`.

**Known costs, in the order to fix them if the numbers say so:**

1. `cutsOf` copies and sorts all clips of every video track on every draw. Cache it per `clips`
   array identity (`WeakMap`).
2. `drawClips` culls but loops over everything. Clips are sorted by start: binary search for the
   first visible one. The same helper serves `hitTest`.
3. `Timeline.tsx` rebuilds `mediaById` and `offline` after every `project-changed`. Memoise on
   content, not on array identity.
4. (Dropped, see above.) Every gesture step sends the full snapshot, including up to 500 history labels. If the 4 ms
   target is missed, first leave `history.entries` out of gesture steps. Patches would need an
   amendment of ADR-0003 and are not planned.

## 6. Budgets (F3.50) — new `crates/engine/src/budget.rs`

### 6.1 Policy

```rust
pub struct MemoryReading { pub budget: u64, pub used: u64 }        // bytes, this process
pub struct BudgetInputs { pub device: DeviceKind, pub vram: Option<MemoryReading>, pub ram_total: Option<u64> }
pub struct Budgets {
    pub source_cache: u64, pub raster_cache: u64, pub image_cache: u64,
    pub max_readers: usize, pub max_hw_readers: usize, pub heavy_threshold: u32,
    pub lookahead: Time, pub half_quality: bool,                    // what `degraded` changes
}
pub enum Pressure { Normal, Tight, Critical }
pub fn budgets(inputs: &BudgetInputs) -> Budgets;                       // pure
pub fn pressure(previous: Pressure, vram: Option<MemoryReading>) -> Pressure; // pure
pub fn degraded(base: Budgets, pressure: Pressure) -> Budgets;          // pure
```

| Adapter | Source cache | Raster cache | Image cache | Readers / hardware |
|---|---|---|---|---|
| Discrete with ≥ 4 GB budget, or no reading | 256 MB | 256 MB | 512 MB | 8 / 4 (today's values) |
| Integrated, or discrete < 4 GB | 192 MB | 128 MB | 384 MB | 8 / 4 |
| RAM ≤ 8 GB, any adapter | 128 MB | 96 MB | 256 MB | 6 / 3 |
| Software | 128 MB | 96 MB | 256 MB | 4 / 0 |

- **Reading (Windows):** wgpu's DX12 device → `GetAdapterLuid` → `IDXGIFactory4::EnumAdapterByLuid`
  → `IDXGIAdapter3::QueryVideoMemoryInfo`. For an integrated GPU use the local segment as well: it
  is system memory there. Needs only the `Win32_Graphics_Dxgi` feature of the `windows` crate we
  have. macOS and failures return `None` = today's values, `Normal` pressure.
- **Pressure:** `Tight` from 85 % of the budget, `Critical` from 95 %; back one level only below
  75 % / 88 %. Read once a second on the preview thread while it is awake.
- **Degradation order:** (1) `Tight`: the derived lane is held (`MemoryPressure`); (2) `Tight`:
  source, raster and image caches halved and evicted at once; (3) `Critical`: at most 2 hardware
  readers and 0.5 s of lookahead; (4) `Critical`: half preview quality while playing (the user's
  setting returns when paused). Device loss stays with the existing recovery.
- Export keeps its own `CacheBudget::EXPORT` and reader limits: it must not depend on what the
  preview does.

**As built (B6), where it differs or adds:**

- **Reading:** the adapter comes from wgpu itself (`Adapter::as_hal`, `raw_adapter()`), so no LUID
  lookup. `ram_total` (`GlobalMemoryStatusEx`, feature `Win32_System_SystemInformation`) is an
  `Option`: unknown counts as enough.
- **Forced budget:** `CUTFRAME_VRAM_BUDGET_MB=<n>` replaces the budget and keeps the real usage, so
  a manual run gets under pressure and recovers when it really frees memory. Tests inject whole
  readings (`PreviewSetup::vram`).
- **Shell:** `PreviewSetup::on_memory_pressure(Pressure)`, on the preview thread, only on changes;
  `Pressure::holds_derived_work()` is true for `Tight` and `Critical`. A preview that gives up its
  GPU reports `Normal`.
- **An idle preview wakes once a second while the level is not `Normal`** (it presents nothing).
  Reading only while awake would leave the shell's jobs held for as long as the user does nothing.
  At `Normal` it sleeps without a timer, as before.
- **What is on screen is never dropped.** Lower limits close only readers that the last frame did
  not use and that are not primed for a clip about to start; the others go when they fall idle.
  So 3 visible hardware readers stay 3 under `Critical`; a layer that appears later decodes in
  software. After recovery that software reader keeps going while it is visible: reopening it would
  stall the picture. Images and source textures of the current frame stay too, also over the budget.
- **Half quality** lowers `Full` only; a user who chose `Half` or a quarter keeps it.

### 6.2 Present-rate log and spans

The 5 s "preview present rate" line gains p50/p95 in ms for `plan`, `fetch`, `convert`, `composite`
and `present` (CPU time to record and submit; GPU time only where timestamp queries already exist),
and `vram_used_mb`, `vram_budget_mb`, `pressure`, `source_cache_mb`, `readers`, `hw_readers`,
`proxy_layers`, `cached_frames`. The same five steps are `tracing` spans at `trace` level.

As built: each step is one field `"p50/p95"` (`convert_ms=1.43/6.29`), because `tracing` allows
about 32 fields per event. `convert` and `composite` count only frames that were composited:
re-presents of an unchanged canvas would hide the cost behind zeros. `present` starts after the
surface is acquired, so it does not count the wait for vsync. The samples live in buffers allocated
once. `cached_frames` comes with the render cache (B7).

**Checked on the reference laptop (B6, release, 2026-12-22).** Three 4K HEVC layers playing into a
960 x 540 window for 12 s (`preview::memory_tests`, ignored) while a forced reading went 50 %, 90 %,
97 %, 50 %:

| Second | Level | Canvas | Source cache | Hardware readers | Presents/s, Iris Xe / RTX 3070 Ti |
|---|---|---|---|---|---|
| 1 | Normal | 960 x 540 | 189 MB | 3 | 138 / 144 |
| 3 | Tight | 960 x 540 | 94 MB | 3 | 135 / 144 |
| 6 | Critical, one layer ended at 5 s | 480 x 270 | 95 MB | 2 | 143 / 144 |
| 8 | Critical, a third layer starts | 480 x 270 | 95 MB | 2, and 1 software | 78 / 130 |
| 11 | Normal | 960 x 540 | 189 MB | 2, and 1 software | 124 / 132 |

The picture never stopped (longest gap 59 ms, at the start). The one visible cost is a third 4K
layer that starts under `Critical` and has to decode in software: about 30 (Iris Xe) and 25 (RTX)
dropped frames in its first second.

### 6.3 The two misses of render-graph.md §13

**Results (B8): render-graph.md §13.** The gather stays (-17 % on the Iris Xe); the 2 ms budget is
still missed by the original measurement. The plan was:

- **4K P010 convert, 3.04 ms (budget 2):** replace the four `textureLoad`s per bilinear tap with one
  `textureGather` per plane component (a non-filtering sampler, coordinates at the shared texel
  corner) and keep the `f32` weights. The arithmetic is the same, so
  goldens and the CPU parity test must pass with their **current** tolerances. Keep it only if it
  saves at least 15 % on the Iris Xe; otherwise revert and record the number. Then accept 3 ms: it
  runs once per source frame, and a proxy frame is a quarter of the pixels.
- **Offline 1080p, 10.9 ms wall (budget 8):** accept. That measurement waits for each frame; the
  export already overlaps upload, render and read-back (`export.md` §10.3). Change the budget row to
  the pipelined number.

## 7. UI

| Where | What | Test ids |
|---|---|---|
| Top bar, new `ui/src/features/jobs/JobsMenu.tsx` + `ui/src/stores/jobStore.ts` | Button with a count, popover list, Cancel. Occludes the native preview like other menus | `jobs-button`, `jobs-list`, `job-row-<id>`, `job-cancel-<id>` |
| `PreviewArea.tsx` `QualityMenu` | "Use proxies" checkbox; badge in the toolbar | `preview-use-proxies`, `preview-proxy-badge` |
| Media bin item | Make / Remove proxy, "P" mark | `media-proxy-make`, `media-proxy-remove`, `media-proxy-ready` |
| `timeline/renderer.ts`, new `cacheStrip.ts` | 3 px strip at the bottom of the ruler; drawn at 40 % while `projectRevision` is older than the project | (canvas; `window.__cutframeE2E` exposes the ranges) |
| Timeline menu | Render preview, Delete rendered preview | `timeline-render-preview`, `timeline-clear-preview` |
| Preferences → Cache | Limit, two checkboxes | `preferences-video-cache-limit`, `preferences-auto-proxies`, `preferences-auto-render-cache` |

Import and export keep their own progress UI; the list shows those jobs as well.

| Key | English | Polish |
|---|---|---|
| `jobs.title` | Background tasks | Zadania w tle |
| `jobs.empty` | Nothing is running | Nic nie działa w tle |
| `jobs.queued` / `jobs.paused` | Waiting / Paused | Oczekuje / Wstrzymane |
| `jobStage.makingProxy` | Making proxy | Tworzenie proxy |
| `jobStage.renderingPreview` | Rendering preview | Renderowanie podglądu |
| `preview.useProxies` | Use proxies | Używaj plików proxy |
| `preview.proxyBadge` | Proxy | Proxy |
| `preview.proxyHint` | Showing a smaller copy. Export always uses the original. | Podgląd z mniejszej kopii. Eksport zawsze używa oryginału. |
| `media.makeProxy` / `media.removeProxy` | Make proxy / Remove proxy | Utwórz proxy / Usuń proxy |
| `timeline.renderPreview` | Render preview | Renderuj podgląd |
| `timeline.clearPreview` | Delete rendered preview | Usuń wyrenderowany podgląd |
| `preferences.videoCacheLimit` | Limit for proxies and rendered previews | Limit dla proxy i wyrenderowanych podglądów |
| `preferences.autoProxies` | Make proxies for heavy media automatically | Automatycznie twórz proxy dla ciężkich plików |
| `preferences.autoRenderCache` | Render heavy parts when idle | Renderuj ciężkie fragmenty w czasie bezczynności |
| `errors.diskFull` | There is not enough free disk space. | Za mało wolnego miejsca na dysku. |
| `errors.cacheFull` | The cache limit is reached. Raise it in Preferences. | Osiągnięto limit pamięci podręcznej. Zwiększ go w Preferencjach. |

## 8. Test plan

- **Jobs:** all present tests stay, unedited except for the `start` signature. New: limit per kind;
  one derived job at a time and its order; dedupe returns the same id; `checkpoint` blocks, resumes
  and returns on cancel; two hold reasons need two releases; list revision and states; a queued job
  can be cancelled; captions, face and tracking still answer `busy`.
- **Store:** missing sidecar, wrong length and wrong version are misses and are deleted; LRU order;
  pinned files stay; failed write leaves nothing.
- **Proxy:** `eligibility` table; timestamps equal the original's within one tick of the source time
  base (CFR, VFR, 120 fps, first pts ≠ 0, rotation 90); a preview frame through the proxy against the
  original: PSNR ≥ 35 dB on SDR, HLG and PQ fixtures, same layer quad; corrupt proxy falls back.
- **Originals only:** a proxy of a solid **red** picture is put under the hash of a **blue** source
  and published. The preview pool shows red; `OfflineRenderer`, still export, video export and colour
  sampling all give blue. The render cache gets the same trick: export with a published segment.
- **Segments:** proptest: undo and redo give the same hashes, moving a run keeps them, every edit that
  changes a heavy frame's plan changes them; one case each for LUT content, media hash, frame rate and
  canvas. A cached segment against the live frame: PSNR ≥ 38 dB.
- **Render cache on hardware (B7)**, ignored, `CUTFRAME_GPU=integrated`, release:
  - `render::timing::cost_of_the_parts_of_a_frame` prints the GPU time of each part next to its
    weight. The first weights counted an effect pass double and a blend mode half.
  - `render_cache::tests::hardware` plays 10 s of 4K HEVC layers at 60 fps in a 1920x1080 window. One
    run on an Iris Xe (segments encoded by NVENC on the PC's other GPU), dropped frames of 540, live /
    cached / live again: 2 layers with glow 14 / 1 / 2; 3 layers with glow, blur and vhs
    81 / 1 / 88; 5 such layers 310 / 2 / 402. The segments rendered at 111, 41 and 15 fps. Live numbers
    vary between runs (2 layers: 0 to 20); one frame at the 5 s boundary between two segments is
    usually dropped.
  - `long_timeline` in `src-tauri/src/bench.rs` times the analysis: target 2 s for 1 h and 500 clips,
    measured p50 0.10 s (every frame heavy: 0.23 s).
- **Budgets:** tables for `budgets`, `degraded`; hysteresis of `pressure`.
- **Vitest:** job store (order, stale revision), strip geometry, menus, preferences, visible range.
- **Scrub harness:** `crates/engine/tests/proxy_scrub_hw.rs`, ignored, modelled on `playback_hw.rs`,
  with `CUTFRAME_GPU=integrated` and `CUTFRAME_TEST_MEDIA`: 200 seeks (as built 60 per clip and file,
  `CUTFRAME_SCRUB_SEEKS`, to stay near a minute) over
  `phone-iphone-4k-hevc-hlg-dv84-30s.mov` and `phone-android-4k60-hevc-30s.mp4`, original and proxy.
  Prints p50/p95. With proxies: some frame ≤ 50 ms, the exact frame ≤ 150 ms (p95). Playback of 4
  tracks of 4K30 with one effect each for 10 s: no dropped frames.
- **e2e** `e2e/specs/21-performance.spec.ts`: import a 4K file, see the job, wait for the mark, badge
  on and off, undo history unchanged, remove the proxy; stack effects, render preview, strip turns
  ready, an edit makes it not ready and undo makes it ready without a new render; clear cache. The
  other specs start with the three automatic options off, so their timing does not change.

## 9. Tasks

| # | Agent | Slice | Main files |
|---|---|---|---|
| B1 | backend | Job kinds, lanes, `start_long`, holds, `checkpoint`, dedupe; move every caller; `list_jobs`, `jobs-changed` | `jobs.rs`, its callers, `ipc/` |
| B2 | backend | Preferences v6; derived store; `diskFull`, `cacheFull`; clear cache order | `preferences.rs`, `media/derived.rs` |
| B3 | backend | Encoder settings, video-only muxer, `make_proxy`, eligibility | `export/encoders.rs`, `export/mux.rs`, `media/proxy.rs` |
| B4 | backend | `PreviewSources`, `for_preview`, `PathMemory` key, fallback, originals-only test | `media/readers/`, `preview.rs` |
| B5 | backend | `derived.rs`: automatic rule, commands, events, publishing; scrub harness | `src-tauri/src/derived.rs`, `ipc/` |
| B6 | backend | `budget.rs`, DXGI reading, degradation, log fields and spans | `budget.rs`, `compositor.rs`, `preview.rs` |
| B7 | backend | Costs, segments, hashes, `PreviewSegment` output, job, playback, lookahead | `render/segments.rs`, `export/run.rs`, `preview.rs`, `derived.rs` |
| B8 | backend | Long-timeline benchmark; fix what misses; `textureGather` trial | `testing/`, `bench.rs`, `convert.wgsl` |
| F1 | frontend | Job list (after B1) | `features/jobs/`, `jobStore.ts` |
| F2 | frontend | Preferences, proxy toggle, badge, media menu (after B5) | `preferences/`, `preview/`, `media-bin/` |
| F3 | frontend | Cache strip and timeline menu (after B7) | `timeline/` |
| F4 | frontend | Draw-time fixes and their measurements (after F3) | `timeline/` |
| F5 | frontend | `21-performance.spec.ts`; automatic options off in other specs | `e2e/` |

B1–B5, F1 and F2 are useful alone (F3.46, F3.48) and can ship before the rest. No devops work: no new
dependency, DLL or CI job. A macOS CI run is needed after B3, B4 and B6 (`cfg` code). Each slice
updates `docs/architecture/` for what it changes; B8 updates the budget table in `render-graph.md`.

## 10. Risks

- **Cost weights are approximate.** They follow the GPU time of one integrated GPU (§8) and do not
  model decoding. The thresholds for software and discrete GPUs were not measured. A wrong weight
  costs disk or a missed strip, never a wrong picture.
- **`Debug` as hash input:** a derive change in a plan type changes every hash. That is only a cold
  cache, and the app version is in the hash anyway. A plan field must never hold something unstable
  (a pointer, a `HashMap`, a generation counter); the proptest in §8 catches it.
- **Encoder sessions:** a paused proxy job keeps one hardware encoder session open during an export.
  If the export's encoder fails to open, its present fallback to the next candidate still applies.
- **A segment is 8-bit 4:2:0**, so a slight change can be seen when playback enters or leaves one on
  fine coloured text. Accepted for a preview; pausing always shows the live picture.
- **Laptops on battery:** automatic work uses energy. The two preferences turn it off; no battery
  detection in this version.
