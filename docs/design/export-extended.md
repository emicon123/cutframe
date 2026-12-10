# Design: extended export (range, saved presets, social presets, cover)

- **Status:** Proposed (task 0650). After implementation this file is a record, not a spec.
- **Date:** 2026-11-29
- **Features:** F2.100 (range), F2.101 (saved presets), F2.102 (estimate follows the range; the
  estimate itself is `done` since 0390), F2.104 (social presets), F2.105 (cover: frame or image,
  embedded in the MP4 and used on the home screen; **cover text is deferred**, see Decisions).
- **Builds on:** `export.md` §4.1 (plan), §4.2 (loop), §4.5 (audio), §4.6 (container), §6 (IPC),
  §7 (UI), §10.2 (0400 as built); `home-screen.md` §4–§5 (`RecentStore`, `covers/`,
  `media://cover/<hash>`); `preferences.md` §6 (UI-only state in `localStorage`).
- **No new ADR, no project-model change, no `schemaVersion` change.** Everything is export settings
  (per export), UI preferences (`localStorage`) or app data (`recent.json`, `covers/`). This keeps
  0650 clear of task 0630, which adds timeline in/out (F2.97) to the model in parallel.

## Decisions

| Topic | Decision | Rejected (why) |
|---|---|---|
| Where the range lives | An optional `range: Option<ExportRange>` (`start`, `end`, flicks) on the **`Video` and `Audio` targets** of `ExportTarget`, not in `VideoExportSettings` (a saved preset must not carry a range) and not in the model | A model field or the F2.97 in/out points (0630 owns them and is uncommitted; a second writer of the model conflicts). A range on `ExportSettings` (a still would need a "range not allowed" rule) |
| Range on the frame grid | Video: first frame `floor(start / F)`, end frame `ceil(min(end, D) / F)` on the export grid; audio starts at the first frame's start and has exactly `floor(frames x F x rate)` samples (same rule as today, shifted). Audio-only: first sample `floor(start x rate)`, last `samples_before(min(end, D))` | Requiring frame-aligned input (the UI fields are frame-aligned anyway; flooring and ceiling keeps the edges inclusive and the rule total) |
| Range validation | Outside ±2^53 flicks → `invalidEdit` (as a still's time). `start < 0`, `end <= start` or `start >= D` → new blocking issue `invalidRange`. `end > D` is clamped to `D` (so "to the end" never fails) | `invalidEdit` for user-typed values (the dialog shows issues, not errors) |
| Range at the edges | Hard cut, like a cut on the timeline. No fade | Automatic 5 ms fades (a look; not asked for) |
| Saved presets (F2.101) | `{ id, name, choice }` records in **`localStorage`** (`export.userPresets.v1`), the same mechanism as the last export folder (`folder.ts`) and the panel layout. Save as preset, apply, delete. Built-in presets stay first | `preferences.json` (Rust has no use for them; every future `VideoExportSettings` change would need a preferences version bump, a migration and a fixture). Presets in the project (not project data) |
| Social presets (F2.104) | **No new mechanism.** Output aspect is always the canvas aspect (export.md §4.1). Vertical is the Shorts preset (0390); square is the canvas preset *1080 × 1080* (project settings) exported with any preset; the dialog also shows a *Square* built-in preset (p1080) that is the default for a square canvas. 4:5 and other platforms' formats are `n/a` (not YouTube formats; CLAUDE.md "Purpose") | An output-aspect option with letterbox or crop in the render graph (a fit mode in the shared graph and the plan; a letterboxed 16:9 edit is a poor Short and YouTube letterboxes by itself; real reframing is per-clip transforms, an editing task). Presets shown only when they match the canvas (the same thing with more rules) |
| Cover source (F2.105) | `cover: Option<ExportCover>` on the `Video` target: `Frame { time }` (a timeline time, normally the playhead; frame that contains it, clamped to the timeline, any time, not only inside the range) or `Image { path }` (`.jpg`, `.jpeg`, `.png`, `.webp`, `.bmp`) | A cover chosen from media-bin assets only (one more import step for a thumbnail made elsewhere). A cover editor with a preview in the dialog (the dialog hides the preview, ADR-0005 §4; the user puts the playhead on the frame before opening it) |
| Cover in the MP4 | One JPEG (long side at most 1920 px, no upscaling; `mjpeg` quality as the still export) as an **attached-picture stream** (`AV_DISPOSITION_ATTACHED_PIC`, `AV_CODEC_ID_MJPEG`); FFmpeg's `mp4` muxer writes it as the iTunes `covr` atom in `moov/udta/meta/ilst`, so `+faststart` keeps it in front. Explorer and most players show it; it is not a playable track. The muxer's `max_interleave_delta` is set to 1 s when the stream exists (§3.3) | A second video track (players would play it). Embedding only the frame at the output size (a 4K JPEG is several MB for no gain). PNG covers (larger; JPEG is what `covr` readers expect) |
| YouTube thumbnail | Not embedded-only: YouTube ignores `covr`. The existing still export (0400, *Frame* target) writes the upload thumbnail; the cover section's hint says so | A sidecar `<name>-cover.jpg` written with every export (a second output file to validate, overwrite and clean up) |
| Cover on the home screen | On a **successful** export with a cover, Rust stores a home-size copy as `covers/<id>.jpg` (`id` = UUID v7 simple form, 32 lowercase hex, so the existing `media://cover/<hash>` route and `valid_hash` serve it unchanged) and sets `customCover` on the project's `recent.json` entry. The listed cover is `customCover` else `cover` | A project-model field (0630 conflict; needs an undoable command and a migration for a value that is not an edit). A cover keyed by content hash (needs a hash of the JPEG; a fresh id per export is enough because `list` prunes unused files) |
| Unsaved project | The id is kept on the document session and written into the entry at the first save | Refusing covers for unsaved projects |
| Cover text | **Deferred to the text engine (task 0510)**: F2.105 stays `partial` ("missing: text on the cover"). Once 0510 lands, a cover with text is a frame of a text clip, or a `Frame` cover rendered with a cover-only text layer through the same render graph | A second text renderer for covers (CPU rasteriser, font loading, shaping) that 0510 would replace or duplicate. Drawing text in the DOM and sending pixels to Rust (pixels over IPC, rule 2) |

## 1. Goal and non-goals

Afterwards the user can: export only part of the timeline (video or audio) with exact A/V
length; save the dialog's video settings as a named preset and reuse or delete it; export a square
video with a preset made for it; give the MP4 a cover from a frame or an image file, which Explorer
and players show and which becomes the project's card on the home screen. The size estimate follows
the range.

**Non-goals:** text on the cover (task 0510); output aspect different from the canvas (letterbox,
crop, reframe); 4:5 or other non-YouTube social formats; ranges in the still target; range fades;
multiple ranges or batch export; resetting a custom home cover (a later export replaces it);
embedding a cover in audio files; F2.97 in/out points themselves (0630).

## 2. User flow

1. **Export dialog, Video or Audio target:** a **Range** row: *Whole timeline* (default) or
   *Custom*. Custom shows **Start** and **End** timecode fields (project frame rate, as in the
   timeline ruler) and a *Set from playhead* button next to each. Defaults when switching to
   Custom: start = playhead, end = timeline end (start = 0 if the playhead is at the end). The
   summary line shows the range's duration and size (`check_export`), and `invalidRange` as a
   blocking issue ("Start must be before end, inside the timeline").
2. **Presets:** the preset select lists *YouTube 1080p, YouTube 4K, Shorts, Square*, then the
   user's presets by name, then *Custom*. *Save as preset…* (next to the select) asks for a name
   inline (1–60 characters after trimming; an existing name, case-insensitive, is replaced after a
   confirmation). When a user preset is selected, *Delete preset* removes it (no undo: UI
   preference, like the folder). A saved preset holds the video fields only (codec, resolution,
   frame rate, quality with the custom Mbps, encoder), never the range, cover, name or folder.
3. **Square:** a 1:1 canvas defaults to the *Square* preset (1080 short side → 1080 × 1080).
   *Shorts* on a square canvas keeps its existing note (YouTube accepts square Shorts).
4. **Cover (Video target only):** *None* (default) / *Frame* / *Image*. *Frame* shows a timecode
   field preset to the playhead with *Set from playhead*. *Image* shows *Choose…* (native file
   picker, filter jpg, jpeg, png, webp, bmp) and the chosen file name. A one-line hint: "Shown in
   Explorer, players and on the home screen. For a YouTube thumbnail, export a frame as an image."
5. **Export** as before. On *Done* the home screen shows the cover for this project from then on.

Nothing here is an edit: no history entry, no `project-changed`, no dirty flag. The range and
cover reset to *Whole timeline* and *None* each time the dialog opens; presets persist.

**In to out (F2.97, task 0495):** when the timeline has an in or out mark, the Range select also
offers *In to out* and opens on it, filled from the marks (a missing in mark means the timeline
start, a missing out mark the timeline end); its start and end stay editable. Without marks the
choice is not listed. No IPC change: it sends the same `range`.

## 3. Engine (`crates/engine/src/export/`)

### 3.1 Plan (`plan.rs`, pure)

```rust
/// A part of the timeline to export, in timeline time; `start` inclusive, `end` exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportRange { pub start: Time, pub end: Time }

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PlanError { /* existing */ ..., #[error("the range is empty or outside the timeline")] InvalidRange }

pub struct ExportPlan {
    // existing fields ...
    /// First exported frame on the export frame grid; 0 for the whole timeline.
    pub first_frame: u32,
    /// Frames `first_frame..first_frame + frames`.
    pub frames: u32,
}
impl ExportPlan {
    /// Timeline time of the first exported frame (`first_frame x F`); audio starts here.
    pub fn start(&self) -> Time;
    // duration() unchanged: frames x F
}

pub fn plan_video_export(project: &Project, settings: &VideoExportSettings,
                         range: Option<ExportRange>) -> Result<ExportPlan, PlanError>;

pub struct AudioPlan { /* existing */ ..., /// First exported sample; 0 for the whole timeline.
    pub first_sample: u64 }
impl AudioPlan { pub fn start(&self) -> Time { sample_offset(first_sample) } }
pub fn plan_audio_export(project: &Project, format: AudioFormat,
                         range: Option<ExportRange>) -> Result<AudioPlan, PlanError>;
```

- `D = project.duration()`; `D = 0` stays `EmptyTimeline` (checked first). With a range:
  `start < 0 || end <= start || start >= D` → `InvalidRange`; `end = min(end, D)`.
- **Video:** `first = floor(start / F)`, `last = ceil(end / F)` (both in `i128`, `F` the export
  frame duration), `frames = last − first`. `None` gives `first = 0`, `frames = ceil(D / F)`, the
  0390 result. `samples = floor(frames x F x rate / FLICKS_PER_SECOND)` unchanged;
  `estimated_bytes` from `frames x F` unchanged (so F2.102 follows the range).
- **Audio only:** `first_sample = floor(start x rate / FLICKS_PER_SECOND)`, end sample
  `samples_before(end)`, `samples = end − first`.
- `TooLong` rules unchanged (`first_frame`, `frames` fit `u32`).

### 3.2 Loop (`run.rs`, `audio.rs`)

- Video: frame `k` of the file renders `render_frame(&project, i64::from(first_frame + k), ..)` on
  the rate-adjusted snapshot; `pts = k`; progress total stays `frames`.
- `AudioEncoder::new(project, sample_rate, samples)` gains `origin: Time` (`plan.start()`): block
  `i` mixes from `origin + sample_offset(i x block)`; `encode_until(until)` stays relative to the
  file start (`Time::from_frames(k + 1, F)`). The audio-only export passes `plan.start()` the
  same way. Whole-timeline exports pass `Time::ZERO`: unchanged output.
- `check_media` (Preparing) stays timeline-wide (simple, conservative); `check_export` lists only
  the media of clips that overlap the range (§4.3).

### 3.3 Cover (`cover.rs`, new; `mux.rs`)

```rust
pub enum CoverSource { Frame { time: Time }, Image { path: PathBuf } }

/// The cover as the MP4 gets it and as the home screen keeps it.
pub struct Cover { pub jpeg: Vec<u8>, pub home_jpeg: Vec<u8> }

/// Renders or decodes the cover. `Frame`: the frame that contains `time` (clamped to the
/// timeline like a still) through `renderer` with `OutputFormat::Rgba8` at
/// `fit_long_side(plan.width, plan.height, 1920)`. `Image`: decoded upright through the
/// still-image path of media import (EXIF rotation, HEIF grids are not needed for the listed
/// extensions), long side at most 1920 (never upscaled). Both encoded with the still export's
/// JPEG settings; `home_jpeg` is the same picture at `POSTER_LONG_SIDE` with `encode_jpeg`.
pub fn make_cover(renderer: &mut OfflineRenderer, project: &Project, plan: &ExportPlan,
                  source: &CoverSource) -> Result<Cover, ExportFailure>;
```

- `ExportRequest` gains `cover: Option<CoverSource>`; `run_export_with` calls `make_cover` once in
  Preparing, after `check_media` and before the encoder candidates (a fallback restart reuses the
  bytes). A decode or read failure of an `Image` is the new `ExportErrorKind::CoverFailed`; a
  `Frame` failure maps through `render_failure` as any frame (`mediaOffline`, `gpu`, ...).
- `Muxer::create_with(path, video, audio, options, cover: Option<&[u8]>)`: with a cover, a third
  stream is added **after** video and audio (their indices do not change): `codec_type = VIDEO`,
  `codec_id = MJPEG`, the JPEG's width and height, `disposition = AV_DISPOSITION_ATTACHED_PIC`.
  Right after `write_header`, one packet with the JPEG bytes (`stream_index` = cover, key flag,
  `pts = dts = 0`) goes through `av_interleaved_write_frame`; `movenc` keeps it as the track's
  cover image and writes `covr` in the trailer. Because FFmpeg's interleaver counts that stream
  but it never gets a second packet, the context's `max_interleave_delta` is set to 1 s (µs field
  on `AVFormatContext`, default 10 s) when a cover is present, so at most about 1 s of A/V packets
  is buffered. **First backend step:** confirm in the pinned 7.1 build (`libavformat/movenc.c`
  `mov_write_covr`, `mux.c` interleaving) and with the container test of §8 that this writes
  `covr`, plays, and keeps the A/V streams intact; if `mp4` refused it, cover embedding is dropped
  and F2.105 is recorded as home-screen-only.
- `ExportSummary` gains `home_cover: Option<Vec<u8>>` (`Cover::home_jpeg`), for `src-tauri`.
- Import of an exported file is unaffected: `probe` already skips attached pictures when it picks
  the video stream (`media/probe.rs`).

## 4. IPC changes (`src-tauri/src/ipc/types.rs`, `src-tauri/src/export/`)

### 4.1 Types

```rust
/// A part of the timeline to export (timeline time, flicks; `start` inclusive, `end` exclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ExportRange { pub start: Time, pub end: Time }

/// Where a video export's cover comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ExportCover {
    /// The frame that contains `time` (normally the playhead), clamped to the timeline.
    Frame { time: Time },
    /// An image file (`.jpg`, `.jpeg`, `.png`, `.webp`, `.bmp`), absolute path. User data.
    Image { path: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)] // no longer Copy
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ExportTarget {
    Video {
        settings: VideoExportSettings,
        /// `None`: the whole timeline.
        range: Option<ExportRange>,
        /// `None`: no cover.
        cover: Option<ExportCover>,
    },
    Audio { format: AudioExportFormat, range: Option<ExportRange> },
    Still { format: StillFormat, time: Time }, // unchanged
}

pub enum ExportIssue {
    // existing ...
    /// Blocking: `start < 0`, `end <= start`, or `start` at or after the timeline end.
    InvalidRange,
    /// Blocking: the cover image does not exist, is a folder, or has another extension.
    CoverMissing,
}

pub enum ExportErrorKind { /* existing */ ..., /// The cover image could not be read or decoded.
    CoverFailed }
```

- `VideoExportSettings` is **unchanged** (a saved preset is exactly one of these).
- `range` and `cover` are `Option` fields that serde fills with `None` when missing; specta emits
  them as `field: T | null`, so the UI always sends them (the existing `buildTarget` gains them).
- `ExportCheck` is unchanged in shape: for a ranged export `duration`, `frames`,
  `estimatedBytes` (and `lowDiskSpace`) describe the range.
- No new commands and no new events. `check_export` and `start_export` take the new fields;
  `ExportOutcome` and `export-report` are unchanged. `RecentProject.cover` keeps its meaning
  ("hash for `media://cover/<hash>`") and now returns `customCover` when set.

### 4.2 Validation in `check` (`src-tauri/src/export/mod.rs`)

- `range` and `Frame` cover times outside ±2^53 flicks → `invalidEdit` (as `Still.time`).
- `PlanError::InvalidRange` → issue `invalidRange` (plan `None`, like `EmptyTimeline`), not an error.
- `Image { path }`: absolute, an existing file, extension in the list (case-insensitive) — else
  `coverMissing`. The file is not decoded in `check` (cheap checks only); decoding errors surface
  as `coverFailed` at export start, in Preparing, within a second.

### 4.3 Offline media

`offline_media(project, window)` takes a time window instead of `Option<Time>`: whole timeline,
the range (clips with `start < range.end && end > range.start`), or a still's single frame. A
`Frame` cover adds the offline media at its time.

### 4.4 Cover recording (`src-tauri`)

- `Prepared` keeps the exported project's `ProjectId` and the session's `file_path` at
  `start_export`.
- On `Done` with `summary.home_cover`, `run_job` calls `RecentStore::set_custom_cover(path,
  bytes)` when the project had a path: writes `covers/<uuid-v7-simple>.jpg` atomically
  (`write_cover`) and sets the entry's `customCover` (no entry for the path → nothing). If the
  project had no path and the session still holds the same `ProjectId`, the id is stored on the
  session (`Session::cover_override`) after writing the file.
- `RecentEntry` gains `#[serde(default, skip_serializing_if = "Option::is_none")] custom_cover:
  Option<String>`. `upsert` keeps the stored `custom_cover` of the same path when the new entry
  has `None` (open and save build entries without it); `record_recent` sets it from
  `Session::cover_override` when present; `duplicate` starts without one; `rename` keeps it.
- `prune_covers` treats `custom_cover` ids as used. `list` returns `custom_cover.or(cover)`.
- `recent.json` stays version 1: the field is optional and additive, an older app ignores it
  (serde ignores unknown fields) and at worst drops it on its next write, which only loses the
  custom cover. A fixture with `customCover` is added to the recent-store tests.

## 5. UI impact (`ui/src/features/export/`, frontend)

- `settings.ts`: `ExportForm` gains `range: { kind: "whole" } | { kind: "custom"; start: Time;
  end: Time }` and `cover: { kind: "none" } | { kind: "frame"; time: Time } | { kind: "image";
  path: string }`; `buildTarget` maps them (`range` and `cover` are `null` for *whole* / *none*;
  a still has neither). Pure and tested.
- `presets.ts`: built-in `square` (`youtube("p1080")`) and `defaultPreset` (square canvas →
  `square`); `presetLabel` also matches user presets.
- `userPresets.ts` (new, pure + storage wrapper like `folder.ts`): `type UserPreset = { id:
  string; name: string; choice: VideoChoice; customMbps: string | null }`; `readUserPresets()`
  parses `export.userPresets.v1` and drops records whose enum keys are unknown (after an update);
  `saveUserPreset(name, choice)` replaces a same-named one (case-insensitive) or appends with
  `crypto.randomUUID()`; `deleteUserPreset(id)`. Blocked storage = no saved presets.
- `ExportDialog.tsx`: Range row (video and audio), Cover row (video), preset select with user
  presets, *Save as preset…*, *Delete preset*. Timecode fields use `formatTimecode` and a new pure
  `parseTimecode(text, rate)` in `ui/src/lib/time.ts` (returns flicks on the project frame grid or
  `null`). The image picker is the dialog plugin's `open({ filters })` (already allowed). The
  dialog still hides the preview; nothing draws over it.
- `summary.ts`: texts for `invalidRange`, `coverMissing`; `outcome.ts`: `coverFailed`.
  `ui/src/i18n/en.ts`: the new strings.
- Home screen: no change (it already renders `media://cover/<hash>` from `RecentProject.cover`).

## 6. Project file

No change. `schemaVersion` stays, no migration, no project fixture. `recent.json` gains an
optional field without a version bump (§4.4).

## 7. Performance budget

- A ranged export of 10 s from the middle of the 1080p30 scenario of export.md §10: time to the
  first `job-progress` with progress within 0.5 s of the whole-timeline export (readers seek once
  to the range start). Measured from the existing `export finished` log line.
- Cover: `make_cover` ≤ 300 ms for a 4K frame or a 24 MP JPEG (one render or decode, one resize,
  one JPEG encode). Logged as a `cover` share in the same log line.
- `check_export` with a cover image: no decode, so no change to its cost.

## 8. Test plan

**Engine, pure (`plan/tests.rs`):** ranges at frame boundaries and inside frames (floor/ceil);
`end > D` clamped; `invalidRange` for `start >= D`, `end <= start`, `start < 0`; `None` equals the
0390 plan bit for bit; `samples` for a range at 29.97 fps / 44.1 kHz never exceeds the video;
audio-only `first_sample` and `samples` at 44.1 and 48 kHz; estimate proportional to the range.

**Engine, FFmpeg/WARP (`tests/export_*.rs`, OpenH264):**

- Range video: a frame-counter fixture exported from frame 30 to 60 shows frames 30..59, 30
  frames, constant step; audio duration equals video within one AAC frame; the A/V sync scene with
  the range starting 0.5 s before the white frame keeps sync (< 1 frame).
- Range audio-only (WAV): exact sample count and the first sample equals the mix at `start`.
- Cover: export with a `Frame` cover and with a PNG `Image` cover; demux the output: one H.264, one
  AAC and one attached-picture MJPEG stream; `ffprobe`-equivalent read of the `covr` via the
  `mov` demuxer; frame count and A/V durations as without a cover; `+faststart` still puts `moov`
  first; the engine's own `probe` of the file picks the H.264 stream (import still works).
- `coverFailed` for a truncated JPEG; no file left.

**src-tauri:** `check_export`: `invalidRange`, `coverMissing`, range-only offline media, ±2^53
`invalidEdit`; serde of the new `ExportTarget` shape (missing `range`/`cover` = `None`);
`recent`: `upsert` keeps `custom_cover`, `list` prefers it, prune keeps it, a v1 fixture with
`customCover` loads and one without still loads; the unsaved-project path stores the override and
the first save writes it; the new `ExportIssue` and `ExportErrorKind` keys serialize as stable keys.

**UI (Vitest):** `buildTarget` with range and cover; `parseTimecode` round-trips `formatTimecode`
at 24, 25, 29.97, 30, 60 fps and rejects junk; user presets parse/save/replace/delete and drop
unknown enum keys; `presetLabel` with user presets; Square default for a 1:1 canvas; the dialog's
Range and Cover rows (set from playhead, image chosen, hidden for still); the new issue and error
texts.

**Manual (done-check):** a ranged 1080p export and an export with each cover kind play in the
Windows Media Player, the Films & TV app and VLC; Explorer shows the cover as the file thumbnail;
the home screen shows the cover after the export, also after saving a previously unsaved project.

**devops:** none.

## 9. Diagram

```mermaid
sequenceDiagram
  participant UI as Export dialog
  participant M as src-tauri
  participant X as export thread
  participant R as RecentStore
  UI->>M: check_export with range and cover
  M-->>UI: ExportCheck for the range, issues
  UI->>M: start_export
  M->>X: plan with first_frame and frames, cover source
  X->>X: make_cover - render frame or decode image, JPEG
  X->>X: muxer with cover stream, frames first_frame plus k, audio from plan start
  X-->>M: summary with home_cover
  M->>R: set_custom_cover for the project path
  M-->>UI: export-report Done, job-finished
```

## 10. Task breakdown

**backend, in order:**

1. Spike + test first: attached-picture MJPEG stream in the `mp4` muxer of the pinned build
   (`covr` written, `max_interleave_delta`, file plays, `probe` ignores it). Report the result
   before step 4.
2. `plan.rs`: `ExportRange`, `InvalidRange`, `first_frame`/`start()`, `first_sample`; the plan
   tests.
3. `run.rs`/`audio.rs`: render from `first_frame`, `AudioEncoder` origin, audio-only origin; the
   range WARP tests.
4. `cover.rs` + `Muxer` cover stream + `ExportRequest.cover` + `CoverFailed` +
   `ExportSummary.home_cover`; the cover tests.
5. IPC: `ExportRange`, `ExportCover`, the `Video`/`Audio` fields, `invalidRange`, `coverMissing`,
   `coverFailed`; `check`/`prepare` validation and the windowed `offline_media`; `pnpm bindings`.
6. `recent.rs` `custom_cover` (upsert, list, prune, `set_custom_cover`), `Session::cover_override`,
   recording on `Done`; tests and fixture. Update `docs/architecture/` (export and persistence
   topics) and tell frontend what changed.

**frontend (after backend step 5):**

1. `parseTimecode` + tests; `settings.ts` range and cover in `ExportForm`/`buildTarget` + tests.
2. Range row (video and audio) with *Set from playhead*.
3. `square` built-in preset and default; `userPresets.ts` + tests; preset select with user
   presets, *Save as preset…*, *Delete preset*.
4. Cover row (none, frame, image picker) and hint; issue and error texts; dialog tests.
5. Update `docs/feature-catalog.md`: F2.100 `done`, F2.101 `done`, F2.102 `done` (estimate follows
   the range), F2.104 `done` (Shorts, Square; 4:5 `n/a` by scope), F2.105 `partial` (missing:
   text on the cover, task 0510), each with a short evidence note.

## 11. As built (backend, 2026-11-29)

- **Spike (step 1): works.** The pinned FFmpeg 7.1 `mp4` muxer takes the attached-picture MJPEG
  stream (index 2, after video and audio) with one packet written right after the header and
  `max_interleave_delta = 1 s`: `covr` is in `moov/udta/meta/ilst`, `+faststart` keeps `ftyp moov
  free mdat`, `ffprobe` lists `mjpeg (attached pic)`, both A/V streams decode in full (frame count,
  AAC length as without a cover), and `engine::media::probe` still picks stream 0. FFmpeg's demuxer
  logs `stream 0, timescale not set` and `EOI missing, emulating` while it parses `covr`; both are
  harmless (the stored JPEG ends with `FFD9`). Tests: `export_mux.rs`
  `a_cover_is_an_attached_picture_and_the_covr_atom_and_leaves_a_v_unchanged`, `export_run.rs`
  `frame_and_image_covers_are_embedded_and_returned_for_the_home_screen`.
- `AudioEncoder::new(project, sample_rate, origin, samples)` and `with_codec(.., origin, samples,
  codec)`: `origin` is the third parameter.
- The cover stream's width and height come from the JPEG's SOF marker (`mux::jpeg_size`).
- `Image` covers are decoded by a new `media::previews::upright_picture(path, max_long_side,
  cancel)` (probe, HEIF grid or `VideoReader`, rotation applied, never upscaled), the same path the
  media posters use.
- Recording the home cover goes through a new `JobHost::export_cover(ExportedCover { project,
  project_file, jpeg })`, called by the job before its `export-report`; `AppState::
  record_export_cover` writes the file and sets the entry (or `Session::cover_override`). An
  unsaved project that got a file while the export ran gets the cover on its current file's
  entry. `Prepared.project_file` is the session's file at `start_export`.
- `check_export`'s offline media for a ranged video or audio export uses the plan's window
  (`plan.start() .. plan.start() + plan.duration()`, on the export grid); a `Frame` cover adds the
  clips at its frame (project grid).
- In TypeScript the new `range` and `cover` fields are optional on the command input types
  (`ExportTarget_Deserialize`: `range?: ExportRange | null`) and nullable on the output types, so
  existing callers still compile; the UI should still send them.
- The `coverFailed` test truncates a JPEG to its first 120 bytes (inside the headers). A JPEG cut
  in the middle of its scan data may still decode (FFmpeg conceals the missing part), so it is not
  guaranteed to be `coverFailed`.

## Risks

- **Interleaving with the cover stream.** If the pinned build still buffers more than expected, the
  fallback is writing the cover packet just before the trailer with the same 1 s delta; the spike
  (step 1) decides.
- **Player quirks with `covr`.** Some players show the cover instead of the first frame before
  playback; that is the intended effect. A player that refuses the file is a blocker found by the
  manual check; the cover is optional per export.
- **Saved presets in `localStorage`** disappear if WebView2's profile is cleared; acceptable for
  UI preferences (same as the folder and layout).
