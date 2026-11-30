# Design: captions, auto captions and subtitle files

- **Status:** Proposed (task 0710). After implementation this file is a record, not a spec.
- **Date:** 2026-11-30
- **Decision record:** ADR-0011 (whisper.cpp via `whisper-rs`, CPU only, models downloaded on
  first use, DTW word timestamps).
- **Features:** F3.01-F3.06.
- **Builds on:** `effects.md` §4.7 (caption tracks, word timings, karaoke), §8 (schema table),
  §12.1 (jobs without 0700); `text.md` and ADR-0009 (`TextStyle`, `SetText`, `SetTextStyle`,
  `TextLayer.spans` / `FillSpan` hook, §5.4); `media-import.md` (`JobManager`); `export.md`
  (`ExportSlot`, offline audio mix); ADR-0003, ADR-0004, ADR-0006.

## Decisions

| Topic | Decision | Rejected (why) |
|---|---|---|
| Caption track | `TrackKind::Caption`, an overlay track of text clips (`ClipSource::Text`), drawn like a text track | A flag on text tracks (every "which track is the caption track" query becomes a scan of flags); a new clip source (duplicates text rendering and styling) |
| Word timings | `ClipSource::Text.words: Vec<CaptionWord>`, clip-local flicks + byte range in `content`; empty for titles and imported SRT | Per-word clips (hundreds of clips, editing a line is a multi-clip edit); timeline-absolute times (every move/trim rewrites them) |
| Word invariant | Words are timing **annotations**: sorted, non-overlapping, inside the clip and on char boundaries, but they need not cover every token of the text | "Words cover the text exactly" (every trim, split and typed character would have to repair it) |
| Highlight style | `TextStyle.highlight: TextHighlight` with `enabled` (text.md toggle pattern); one more `TextStyleValue` variant | A caption-only style type (batch styling and presets would need two paths) |
| Karaoke | The plan turns the word active at `t` into one `FillSpan` (fill colour + optional rounded box); glyph positions never change | Per-character styles (0590); progressive fill (more raster work, not asked) |
| Adding captions | One command `AddCaptions` that creates a new caption track; used by transcription and by import (label differs) | Reusing `AddClips` (no words, no frame rounding of lines, no track creation for this kind) |
| Line split / merge | `SplitCaption { clip, at: byte }` and `MergeCaptions { clips }`; timing edits reuse `trim_clip` / `move_clips` | New retime commands (trim and move already are gestures with clamping) |
| Timeline split of a caption | `SplitClips` partitions words by time and the text at the matching word boundary | Leave the full text on both halves (duplicated captions) |
| Text edit | `SetText` keeps word times when the token count is unchanged, else spreads them by character count | Dropping word timings on any edit (karaoke lost after fixing a typo) |
| Job | `JobManager::start_dedicated`, a `TranscriptionSlot` (one at a time, `busy`), stages `downloadingModel` / `extractingAudio` / `transcribing`, result applied with `edit_when_idle` | Waiting for 0700's queue |
| Subtitle files | Pure parsers / writers in `app_core::subtitles`; file I/O in `src-tauri` on `spawn_blocking` | Parsing crates (`srtlib`, `ass` parsers: small formats, our tolerance rules, fewer deps) |
| Burn-in | The normal render of every visible caption track; hidden = not burned in | An export option (a second switch for what the eye icon already says) |

## 1. Goal and non-goals

Afterwards the user can: transcribe the timeline's sound offline into a caption track
(language: Polish, English, ... or auto; model: accurate or fast), with lines that fit on screen
and per-word timing; see and edit the captions in a list (text, start/end, split, merge, delete);
style all captions of a track at once or with a preset; switch on a karaoke highlight of the
spoken word (colour, optional box); import SRT, ASS and LRC files as a caption track; export a
caption track as SRT or plain text; and export the video with the visible captions burned in.

**Non-goals:** translation; speaker labels; GPU transcription (ADR-0011); transcribing a single
media file outside the timeline; live captions during playback; per-character styling and the
text-preset library (0590); WebVTT, ASS or LRC export; soft subtitle streams in the MP4 (YouTube
takes the SRT upload); ASS positioning, animation and per-line styles beyond §8.2; a job list.

## 2. User flow

- **Auto captions** (*Captions -> Auto captions...* in the Edit menu and the captions panel
  button): a dialog with *Language* (Auto, Polski, English, Deutsch, ...; default: the last used,
  initially the UI locale's language), *Model* (Accurate / Fast with sizes and "downloaded"
  badges), *Style* (the caption presets, §6), *Start*. If the chosen model is not downloaded, the
  dialog first shows a consent step: "Download the speech model (574 MB) from huggingface.co? It is
  stored on this computer and used offline afterwards." with *Download and start* / *Cancel*.
  While the job runs the dialog shows the stage (downloading x of y MB, preparing audio,
  transcribing NN %) and *Cancel*; closing the dialog keeps the job running and the status bar
  shows its progress. On success a new caption track appears at the top of the overlay section,
  the captions panel opens on it, and a toast says how many lines were added. **Undo removes the
  whole result in one step** (`addCaptions`). Starting while one runs: the button is disabled; the
  backend answers `busy` anyway. A cancelled download resumes on the next start.
- **Captions panel** (a *Captions* tab next to *Media* in the left panel): a track picker (caption
  tracks of the project; empty state with *Auto captions...* and *Import subtitles...*), then one
  row per caption clip in time order: start, end (timecodes, editable), text (multi-line field).
  - Clicking a row selects the clip and moves the playhead to its start.
  - Editing text is the `set_text` gesture (update per frame, commit on blur / `Ctrl+Enter`,
    `Escape` cancels), one history entry `setText`.
  - Editing start or end commits `trim_clip` (start or end edge) with the typed time; dragging on
    the timeline works as for any clip. Clamping rules of `trim_clip` apply.
  - *Split* (button, or `Ctrl+Shift+Enter` in the text field) splits at the caret
    (`split_caption`, one entry `splitCaption`). *Merge with next* (button or `Ctrl+M` on a row)
    merges the row with the next one (`merge_captions`, one entry `mergeCaptions`); with several
    rows selected (`Shift`/`Ctrl`-click) it merges them. *Delete* (`Delete` on a row) uses
    `delete_clips`.
- **Batch styling (F3.03):** with a caption clip selected, the inspector's text style sections get
  an *Apply to all captions on this track* switch (on by default for caption clips); while on,
  every style edit sends `set_text_style` with every clip id of the track: one history entry per
  edit. *Preset* (a row of swatches above the style sections) sends `set_text_style` with
  `TextStyleValue::Style(preset)` for all clips of the track (one entry). *Position* (vertical
  slider in the captions panel header) sends `set_clip_property(PositionY)` for all clips (a
  gesture, one entry).
- **Karaoke (F3.04):** in the inspector's text style, a *Highlight spoken word* section with an
  on/off switch, colour, and *Box* (switch + colour); a `TextStyleValue::Highlight` like every
  other sub-style. The preview shows it live during playback; clips without word timings (imported
  SRT) show no highlight, and the section shows a hint ("needs word timings: auto captions or ASS
  karaoke").
- **Import subtitles (F3.05):** *File -> Import subtitles...* (filter `.srt .ass .ssa .lrc`); the
  file becomes a new caption track with the preset style (ASS: its main style mapped, §8.2). One
  undo step `importSubtitles`. Parse failure: an error toast (`invalidSubtitles`); lines with bad
  times are skipped and counted in the toast.
- **Export subtitles (F3.06):** in the captions panel menu and *File -> Export subtitles...*:
  format SRT or TXT, then the save dialog (default name `<project>.srt`). Not an edit.
- **Burn-in (F3.06):** nothing to do: export renders visible caption tracks; hide the track (eye
  icon) to export without them. The export dialog shows a line "Captions: burned in (N tracks)" /
  "Captions: hidden" from the project state, nothing to toggle.

## 3. Model changes (`app-core`)

### 3.1 Types

```rust
// model.rs
pub enum TrackKind { Video, Audio, Text, Caption }       // Caption: overlay section
// next_track_name: Caption -> "Captions N"

pub enum ClipSource {
    ..,
    Text {
        content: String,
        style: crate::text::TextStyle,
        /// Word timings (captions); empty for titles and for captions without timings.
        words: Vec<crate::captions::CaptionWord>,
    },
}

// captions.rs (new module, re-exported from lib.rs)
/// The longest `words` list of one clip.
pub const MAX_CAPTION_WORDS: usize = 2_000;

/// When one word of a caption is spoken, relative to the clip start, and which bytes of the
/// clip's `content` it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct CaptionWord {
    /// Clip-local, `0 <= start <= end <= clip.duration`.
    pub start: Time,
    pub end: Time,
    /// Byte range `byte_start..byte_end` of `content`, non-empty, on char boundaries.
    pub byte_start: u32,
    pub byte_end: u32,
}

// text.rs
pub struct TextStyle { /* 0510 fields */, pub highlight: TextHighlight }

/// The spoken word of a caption with word timings (F3.04). Paint only, never reflows.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TextHighlight {
    pub enabled: bool,            // default false
    pub color: Rgba8,             // fill of the spoken word, default #ffd400ff
    pub box_enabled: bool,        // default false
    pub box_color: Rgba8,         // rounded box behind the word, default #e0245eff
}

// command/text.rs
pub enum TextStyleValue { .., Highlight(TextHighlight) }
```

`TextHighlight` has no numeric fields, so `TextStyle::check` is unchanged. Box padding and radius
are engine constants (§5).

**Invariants added to `Project::validate`:**
- `ClipSource::Text` is valid on `Text` **and** `Caption` tracks (same rules as today); nothing
  else is valid on a caption track; caption tracks are in the overlay section.
- Per text source: `words.len() <= MAX_CAPTION_WORDS`; for each word `0 <= start <= end <=
  duration`, `byte_start < byte_end <= content.len()`, both on char boundaries; words sorted by
  `start` with `w[i].end <= w[i+1].start` and `w[i].byte_end <= w[i+1].byte_start`. New error
  `ValidationError::CaptionWords { clip }`.
- Words are allowed on text tracks too (no extra rule); only caption tracks create them.

### 3.2 Pure helpers (`captions.rs`)

```rust
/// Tokens of `content`: maximal runs of non-whitespace chars, as byte ranges.
pub fn tokens(content: &str) -> Vec<Range<u32>>;

/// Words after `content` changed from `old` (with `words`) to `new`, for a clip of `duration`:
/// - `words` empty -> empty (a caption without timings stays without);
/// - `new` has no tokens -> empty;
/// - same token count as `old` -> same times, ranges of the new tokens;
/// - otherwise the span `words[0].start..words.last().end` is divided over the new tokens in
///   proportion to their char counts (integer flicks, contiguous, last ends at the span end).
pub fn retime_words(old: &str, words: &[CaptionWord], new: &str, duration: Time) -> Vec<CaptionWord>;

/// Words spread over `0..duration` by char count (merge of a clip without timings into one with).
pub fn spread_words(content: &str, duration: Time) -> Vec<CaptionWord>;

/// A recognised word in timeline time (from `speech`, ADR-0011 §6), text already trimmed.
pub struct TimedWord { pub text: String, pub start: Time, pub end: Time }

pub struct SegmentOptions {
    pub max_chars: usize,        // default 32 (vertical presets 20), chars incl. spaces
    pub max_duration: Time,      // default 5 s
    pub min_gap: Time,           // a pause this long starts a new line, default 600 ms
}
/// Groups recognised words into caption lines (§3.4).
pub fn segment(words: &[TimedWord], options: &SegmentOptions) -> Vec<NewCaption>;

/// One caption to add: timeline times, the text, words relative to `start`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewCaption { pub start: Time, pub end: Time, pub text: String, pub words: Vec<CaptionWord> }
```

`NewCaption` is internal (not an IPC type): transcription and import build it in Rust.

### 3.3 Word timings in existing edits

- **Trim, ripple, follow-main shifts** (`timeline::retime_keyframes`, the "props valid after the
  duration or content changed" hook): words shift by `-content_shift` and are **clamped** into
  `0..=duration` (a word cut off by a trim becomes zero-length and is never highlighted; text is
  untouched). Moves change no clip-local time.
- **`SplitClips` on a clip with words** (`cut::split_clip`): `k` = index of the first word with
  `start >= offset`. If `0 < k < n`: left keeps `content[..b].trim_end()` and words `..k` (ends
  clamped to `offset`); right gets `content[b..]` (with `b = words[k].byte_start`) and words
  `k..` shifted by `-offset` in time and `-b` in bytes. If `k == 0` or `k == n`, the text is not
  divided (the existing text-clip rule: both halves keep the content), the half without timed
  words gets `words` empty. Clips without words split as today.
- **Copy, paste, duplicate, delete, move between caption tracks:** clone the source; no rule.
  Moving a clip between a text and a caption track is rejected (`invalidEdit`, kinds differ), as
  between any two kinds. Paste of caption clips goes to caption tracks (`clipboard.rs` section
  rule gains `Caption` next to `Text`).

### 3.4 Segmenting a transcript

`segment` walks the words in order and closes the current line **before** a word when any of:
1. the line is not empty and `word.start - line_end >= min_gap` (a pause);
2. adding `" " + word` makes the line longer than `max_chars` chars;
3. `word.end - line_start > max_duration`;
4. the previous word ends with `.`, `?`, `!` or `…` (sentence end);
5. the previous word ends with `,`, `;` or `:` and the line already has at least
   `max_chars * 6 / 10` chars (prefer breaking at a clause).

A single word longer than `max_chars` is its own line (the renderer wraps it). Line text is the
words joined with one space; words get byte ranges in that text and times relative to the first
word's start. Line `start` = first word start, `end` = last word end + 200 ms hold, capped at the
next line's start. No line has zero duration (a word with `end <= start` gets 1 frame).

### 3.5 Commands

| Command | Label key | G | Effect |
|---|---|---|---|
| `AddCaptions { captions: Vec<NewCaption>, style: TextStyle, position_y: f32, origin: CaptionOrigin }` | `addCaptions` (`Transcription`) / `importSubtitles` (`Import`) | | Adds a new caption track at the top of the overlay section (`next_track_name`) and one text clip per caption: start and end **rounded to the project frame grid** (nearest; at least 1 frame), overlaps resolved by moving a start to the previous end (a line left shorter than 1 frame is dropped), empty text dropped, words shifted by the start's rounding delta and clamped into the clip. Each clip: `content = text`, `style`, `words`, default visual props with `position.y = position_y`, name = first line (40 chars). Errors: `InvalidValue` (no caption left, style out of range, `position_y` not finite or outside -0.5..=0.5, text longer than `MAX_TEXT_LEN`). Undo removes track and clips. |
| `SplitCaption { clip: ClipId, at: u32 }` | `splitCaption` | | Splits one caption-track clip at byte `at` of its content (char boundary, `0 < at < len`). Left text `content[..at].trim_end()`, right `content[at..].trim_start()`; both non-empty after trimming. Split time: with words, the start of the first word with `byte_start >= at` (none: the last word's end); without words, `duration x chars(left) / chars(all)`; rounded to the frame grid. Words partitioned as in §3.3. Right half: new id, same style and visual (keyframes partitioned like `SplitClips`). Errors: `ClipNotFound`, `TrackLocked`, `InvalidValue` (not a caption-track clip, bad `at`, a half shorter than 1 frame). |
| `MergeCaptions { clips: Vec<ClipId> }` | `mergeCaptions` | | `>= 2` clips on one caption track that are consecutive in track order (no other clip between; gaps allowed). The first clip extends to the last clip's end; content = contents joined with `" "`; words: each clip's words shifted by `(clip.start - first.start)` and by its byte offset in the joined text; if some clips have words and others not, those get `spread_words` over their own range; if none has words, none. Style and visual of the first. The other clips are removed. Errors: `ClipNotFound`, `TrackLocked`, `InvalidValue` (fewer than 2, different tracks, not consecutive, not a caption track, result longer than `MAX_TEXT_LEN`). |
| `SetText` (changed) | `setText` | G | Also sets `words = retime_words(old, words, new, duration)`. As a gesture each update starts from the base (ADR-0006), so re-timing is deterministic while typing. |
| `SetTextStyle` (changed) | `setTextStyle` | G | New variant `Highlight(TextHighlight)`. Batch styling = one call with every clip of the track. |

`CaptionOrigin { Transcription, Import }` only picks the history label. `HistoryLabel` gains
`AddCaptions`, `ImportSubtitles`, `SplitCaption`, `MergeCaptions`. Each user action above is one
history entry; the whole transcription result is one entry.

### 3.6 Subtitle files (`app_core::subtitles`, pure)

```rust
pub enum SubtitleFormat { Srt, Txt }                         // export (IPC type, specta)
pub struct ParsedSubtitles { pub captions: Vec<NewCaption>, pub style: Option<TextStyle>, pub skipped: u32 }
pub enum SubtitleError { Empty, NotSubtitles }               // nothing usable / unknown format

/// UTF-8 (BOM stripped), UTF-16 LE/BE with BOM, else Windows-1250 (old Polish SRT files;
/// a 128-entry table, no crate).
pub fn decode(bytes: &[u8]) -> String;
pub fn parse_srt(text: &str) -> Result<ParsedSubtitles, SubtitleError>;
pub fn parse_ass(text: &str, canvas_height: u32) -> Result<ParsedSubtitles, SubtitleError>;
pub fn parse_lrc(text: &str) -> Result<ParsedSubtitles, SubtitleError>;
/// By extension (`srt`, `ass`/`ssa`, `lrc`), case-insensitive.
pub fn parse(extension: &str, text: &str, canvas_height: u32) -> Result<ParsedSubtitles, SubtitleError>;
pub fn write_srt(track: &Track) -> String;
pub fn write_txt(track: &Track) -> String;
```

- **SRT:** CRLF or LF; blocks separated by blank lines; the index line is optional; times
  `HH:MM:SS,mmm` (also `.`); `-->` with optional position suffix ignored; text lines joined with
  `\n`; tags `<i> <b> <u> <font ...>` and `{\...}` stripped. Times convert exactly
  (`ms x 705_600` flicks). A block with unparsable times or `end <= start` is skipped (counted).
- **ASS/SSA:** `[Events]` `Format:` line gives the field order; `Dialogue:` lines, `Text` is the
  rest of the line after the last comma field; `\N` and `\n` -> newline, `\h` -> space, override
  blocks `{...}` stripped. **Karaoke tags** `\k`, `\kf`, `\K`, `\ko` (centiseconds) become words:
  each tagged syllable run up to the next tag is one word, times accumulate from the line start.
  `Comment:` lines ignored. Times `H:MM:SS.cc`.
- **ASS style mapping (subset):** the `[V4+ Styles]` style used by most dialogue lines maps to
  `TextStyle`: `Fontname` -> `font.family`; `Bold` (-1/1) -> weight 700; `Italic`;
  `Fontsize / PlayResY` -> `size` (PlayResY default 288; clamped to the range); `PrimaryColour`
  (`&HAABBGGRR`, alpha inverted) -> `fill.color`; `Outline > 0` -> stroke on, colour
  `OutlineColour`, width `Outline / Fontsize` em (clamped); `Shadow > 0` -> shadow on, colour
  `BackColour`, distance `Shadow / Fontsize` em, angle 45; `BorderStyle = 3` -> background on with
  `OutlineColour` (libass behaviour), stroke off; `Alignment` (numpad) -> `align` left/centre/right
  (the vertical part is ignored: captions use the dialog's position). Everything else (margins,
  scale, spacing, per-line styles, `\pos`, animation) is ignored. `SecondaryColour` is ignored too:
  karaoke highlight colour stays the preset's.
- **LRC:** lines `[mm:ss.xx]text` (several time tags per line allowed, each makes a caption);
  metadata tags (`[ar:...]`, `[ti:...]`, `[offset:+/-ms]` applied) ignored otherwise; enhanced
  word tags `<mm:ss.xx>` stripped (not used as words); each caption ends at the next caption's
  start, the last one after 3 s; empty lines end the previous caption.
- **SRT export:** every clip of the track in order, index from 1, `start`/`end` in ms rounded
  down/up (`flicks / 705_600`, end rounded up so a line is never shorter), `\n` kept, CRLF line
  endings, UTF-8 without BOM. Clips with empty text are skipped. Hidden or locked state does not
  matter.
- **TXT export:** one caption per line, inner newlines replaced with a space, LF endings.

## 4. IPC changes

All commands follow ADR-0003. New types are exported through tauri-specta; `pnpm bindings`
regenerates `ui/src/bindings.ts`. `TrackKind::Caption`, `ClipSource::Text.words`,
`TextStyle.highlight` and `TextStyleValue::Highlight` reach the UI through the existing project
state and `set_text_style`.

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum SpeechModel { Accurate, Fast }

#[derive(Debug, Clone, Serialize, specta::Type)] #[serde(rename_all = "camelCase")]
pub struct SpeechModelInfo {
    pub model: SpeechModel,
    /// Download size in bytes, decimal string (ADR-0003 §3).
    pub bytes: String,
    pub downloaded: bool,
    /// Bytes of an interrupted download already on disk (decimal string), if any.
    pub partial_bytes: Option<String>,
}

#[derive(Debug, Clone, Deserialize, specta::Type)] #[serde(rename_all = "camelCase")]
pub struct TranscriptionSettings {
    pub model: SpeechModel,
    /// Whisper language code ("pl", "en", ...); `None` = detect.
    pub language: Option<String>,
    /// Style of the new captions (a preset from the UI).
    pub style: TextStyle,
    /// Vertical position of the captions, canvas heights from the centre (-0.5..=0.5).
    pub position_y: f32,
    /// Characters per caption line (10..=80); the UI sends 32, or 20 for a vertical canvas.
    pub max_chars: u32,
    /// The user agreed to download the model if it is missing.
    pub allow_download: bool,
}

/// The models and whether they are on disk.
#[tauri::command] #[specta::specta]
pub async fn list_speech_models(state: State<'_, AppState>) -> Result<Vec<SpeechModelInfo>, IpcError>;

/// Deletes a downloaded model (and its partial file). Errors: `busy` (a transcription runs), `io`.
#[tauri::command] #[specta::specta]
pub async fn delete_speech_model(state: State<'_, AppState>, model: SpeechModel) -> Result<(), IpcError>;

/// Transcribes the whole timeline's sound (the current snapshot) into a new caption track.
/// Progress: `job-progress` with stages `downloadingModel` (bytes done / total),
/// `extractingAudio` (samples done / total), `transcribing` (whisper's percentage); then
/// `transcription-report` (success only) and `job-finished`. The track is added as one undo
/// step (`addCaptions`) once no gesture is open.
/// Errors (immediate): `busy` (one runs), `invalidEdit` (nothing audible: no audio clips, timeline
/// longer than 60 min, language code unknown, settings out of range), `unavailable` (model missing
/// and `allowDownload` false; CPU without AVX2/FMA). Job results: `cancelled`, `network`
/// (download failed; resumable), `modelRejected` (size or SHA-256 mismatch, file deleted), `io`,
/// `internal`. A project closed or replaced while it ran finishes with `cancelled` and adds nothing.
#[tauri::command] #[specta::specta]
pub async fn start_transcription(state: State<'_, AppState>, settings: TranscriptionSettings)
    -> Result<JobId, IpcError>;
// cancel: the existing `cancel_job(id)`.

/// Splits a caption at a byte offset of its content (`splitCaption`); returns the right half.
/// Errors: `trackLocked`, `invalidEdit`.
#[tauri::command] #[specta::specta]
pub fn split_caption(app: AppHandle, state: State<'_, AppState>, clip: ClipId, at: u32)
    -> Result<ClipId, IpcError>;

/// Merges consecutive captions of one caption track (`mergeCaptions`); returns the merged clip.
/// Errors: `trackLocked`, `invalidEdit`.
#[tauri::command] #[specta::specta]
pub fn merge_captions(app: AppHandle, state: State<'_, AppState>, clips: Vec<ClipId>)
    -> Result<ClipId, IpcError>;

#[derive(Debug, Clone, Serialize, specta::Type)] #[serde(rename_all = "camelCase")]
pub struct SubtitleImport { pub track: TrackId, pub captions: u32, pub skipped: u32 }

/// File dialog (`.srt .ass .ssa .lrc`), then parse on `spawn_blocking` and add one caption track
/// (`importSubtitles`). The ASS style, when present, replaces `style`. `None` when cancelled.
/// Errors: `io`, `invalidSubtitles` (nothing usable), `invalidEdit`.
#[tauri::command] #[specta::specta]
pub async fn import_subtitles_dialog(app: AppHandle, state: State<'_, AppState>,
    filter_label: String, style: TextStyle, position_y: f32)
    -> Result<Option<SubtitleImport>, IpcError>;

/// Save dialog (default `<project name>.<ext>`), then writes the track on `spawn_blocking`.
/// Returns the written path, `None` when cancelled. Errors: `invalidEdit` (not a caption track),
/// `io`.
#[tauri::command] #[specta::specta]
pub async fn export_subtitles_dialog(app: AppHandle, state: State<'_, AppState>,
    track: TrackId, format: SubtitleFormat, filter_label: String)
    -> Result<Option<String>, IpcError>;
```

**Event** (`events.rs`), emitted once just before a successful transcription's `job-finished`:

```rust
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptionReport {
    pub job_id: JobId,
    /// The new caption track; `None` when nothing was recognised (no track added).
    pub track: Option<TrackId>,
    pub captions: u32,
    /// The language whisper used (code, data not UI text), e.g. "pl".
    pub language: String,
}
```

**`JobStage`** gains `DownloadingModel`, `ExtractingAudio`, `Transcribing`. **`IpcError`** gains
`Network` (a download failed; retry resumes), `ModelRejected` (downloaded model failed
verification) and `InvalidSubtitles` (a subtitle file had nothing usable). `JobHost` gains
`transcription_report(&self, TranscriptionReport)`.

### 4.1 Job (`src-tauri/src/speech.rs`)

```rust
/// The running transcription, if any (like `ExportSlot`).
#[derive(Debug, Default)]
pub struct TranscriptionSlot { running: Mutex<Option<JobId>> }
// AppState gains `transcription: Arc<TranscriptionSlot>`; quit cancels it (no prompt).
```

`start_transcription`: check the slot (`busy`), CPU features, settings and the snapshot
(audible clips, <= 60 min), model presence vs `allow_download`; take the slot; then
`jobs.start_dedicated(JobStage::DownloadingModel or ExtractingAudio, "transcribe",
ThreadPriority::BelowNormal, body)`. The body, with the snapshot and its `ProjectId` captured:

1. **`downloadingModel`** (only when missing): `tauri::async_runtime::block_on` a `reqwest` GET
   with `Range: bytes=<part len>-` into `<file>.part` (append; a `200` instead of `206` truncates
   and starts over), `chunk()` loop checking the cancel flag, progress = bytes / total; then size +
   SHA-256 (`sha2`), rename. Errors `network`, `modelRejected`, `io`.
2. **`extractingAudio`**: `engine::speech::mix_speech_audio(&snapshot, cancel, progress)` ->
   `Vec<f32>` 16 kHz mono (§5.1).
3. **`transcribing`**: `speech::Transcriber::load(path)` then `transcribe(&samples, language,
   cancel, progress) -> Transcript { language, words: Vec<TimedWord> }` (ADR-0011 §6).
4. `captions::segment(words, SegmentOptions { max_chars, .. })`; empty -> report with `track:
   None`, finish `Ok`.
5. `edit_when_idle(ctx, |doc| ...)`: if `doc.project().id != snapshot.id`, give up (`cancelled`);
   else `doc.execute(AddCaptions { .., origin: Transcription })`, remember the new track id.
6. `transcription_report`, clear the slot, `finish(Ok)`. Every exit path clears the slot (a
   guard, as the export does).

### 4.2 Flow

```mermaid
sequenceDiagram
  participant UI as Auto captions dialog
  participant IPC as start_transcription
  participant Job as transcribe thread (below normal)
  participant DL as reqwest download
  participant Eng as engine::speech mix
  participant W as speech (whisper.cpp)
  participant Doc as Document
  UI->>IPC: listSpeechModels()
  UI->>UI: consent if not downloaded
  UI->>IPC: startTranscription(settings, allowDownload)
  IPC-->>UI: JobId (or busy / unavailable / invalidEdit)
  IPC->>Job: start_dedicated(snapshot)
  opt model missing
    Job->>DL: GET Range from .part
    DL-->>UI: job-progress downloadingModel
    Job->>Job: size + SHA-256, rename
  end
  Job->>Eng: mix timeline -> 16 kHz mono
  Eng-->>UI: job-progress extractingAudio
  Job->>W: transcribe(language, abort = cancel flag)
  W-->>UI: job-progress transcribing
  Job->>Job: captions::segment
  Job->>Doc: edit_when_idle: AddCaptions (one undo step)
  Doc-->>UI: project-changed
  Job-->>UI: transcription-report, job-finished Ok
```

```mermaid
stateDiagram-v2
  [*] --> Idle
  Idle --> Downloading: start, model missing, consent given
  Idle --> Extracting: start, model present
  Downloading --> Extracting: verified
  Downloading --> Idle: cancel / network / modelRejected (part file kept unless rejected)
  Extracting --> Transcribing
  Transcribing --> Applying: words recognised
  Transcribing --> Idle: nothing recognised (report, no track)
  Applying --> Idle: AddCaptions applied when no gesture is open
  Extracting --> Idle: cancel
  Transcribing --> Idle: cancel (abort callback)
  Applying --> Idle: project replaced (cancelled)
```

## 5. Engine impact

### 5.1 Speech audio (`engine/src/speech.rs`, new, small)

```rust
pub const SPEECH_SAMPLE_RATE: u32 = 16_000;
/// The timeline's mix (the export mixer: `AudioSources` + `mix_block`, muted tracks silent),
/// from 0 to the timeline end, downmixed to mono and resampled to 16 kHz with `swresample`.
/// Checks `cancel` per block; `progress(done, total)` in samples.
pub fn mix_speech_audio(project: &Project, cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64)) -> Result<Vec<f32>, MediaError>;
```

No real-time thread is involved; it runs on the job thread with its own readers (like an
audio-only export). Exact block timing reuses `sample_offset` as in `export/audio.rs`.

### 5.2 `crates/speech` (new crate, ADR-0011)

```rust
pub struct ModelFile { pub model: SpeechModelKind, pub file: &'static str, pub url: &'static str,
                       pub bytes: u64, pub sha256: &'static str }
pub const MODELS: [ModelFile; 2];
pub fn cpu_supported() -> bool;                       // avx2 && fma
pub fn language_known(code: &str) -> bool;            // whisper_lang_id
pub struct Transcriber { .. }                          // owns WhisperContext (DTW preset)
impl Transcriber {
    pub fn load(path: &Path, model: SpeechModelKind) -> Result<Self, SpeechError>;
    pub fn transcribe(&mut self, samples: &[f32], language: Option<&str>, cancel: &AtomicBool,
                      progress: &mut dyn FnMut(f32)) -> Result<Transcript, SpeechError>;
}
pub struct Transcript { pub language: String, pub words: Vec<app_core::captions::TimedWord> }
/// Pure: whisper tokens of one segment -> words (testable without a model).
pub fn group_tokens(tokens: &[Token], segment_end: Time) -> Vec<TimedWord>;
pub struct Token { pub bytes: Vec<u8>, pub special: bool, pub start: Time, pub end: Time }
```

`FullParams`: greedy sampling (`best_of = 1`, fast and adequate for captions), `no_context = true`
(less repetition drift), `suppress_blank = true`, `print_*` off, `token_timestamps = true`,
`n_threads = min(available_parallelism, 8)`, abort callback = cancel flag, progress callback.
Segments whose `no_speech` probability is above 0.6 are dropped (silence hallucinations).

### 5.3 Plan: karaoke (`render/plan.rs`)

In `layer()` for `ClipSource::Text { content, style, words }`: when `style.highlight.enabled` and
`words` is not empty, `local = t - clip.start`; the active word is the last with `start <= local`
if `local < end` (binary search). It becomes one span:

```rust
pub struct FillSpan {
    pub range: Range<u32>,
    pub fill: TextFill,
    /// A rounded box behind the span's glyphs (karaoke box), drawn after the text background.
    pub background: Option<Rgba8>,
}
// span: range = byte_start..byte_end, fill = TextFill { color: highlight.color, gradient: off },
//       background = highlight.box_enabled.then_some(highlight.box_color)
```

Hidden tracks are already skipped, so a hidden caption track is neither previewed nor burned in.
Caption tracks are drawn exactly like text tracks (`TrackKind::Caption` next to `Text` in the
plan's track loop); there is no other plan change. Preview and export use the same plan, so the
highlight is identical in both.

### 5.4 Text raster (`engine/src/text/raster.rs`)

- A span with `background` draws, per visual line the span's glyphs are on, a rounded rectangle
  from the first glyph's left to the last glyph's right edge, line top to line bottom (ascent +
  descent of the line), padded by `HIGHLIGHT_BOX_PADDING = 0.12` em and with radius
  `HIGHLIGHT_BOX_RADIUS = 0.2` em, after the text background (step 1) and before the shadow.
- **No jitter:** the layer rectangle must not depend on which word is active. The margin rule of
  `text.md` §5.2 step 3 gains `0.12 em` when `highlight.enabled && highlight.box_enabled`
  (whether a span exists or not), so `measure` returns the same size on every frame.
- Cache: a new active word is a new raster key (spans are in the key): one re-raster per word
  change (a few per second), cache hits in between.

### 5.5 Export, audio thread

Export needs no change: `OfflineRenderer` runs the same plan and raster. Nothing touches the
real-time audio callback; the speech mix runs on the job thread.

## 6. UI impact

- `ui/src/features/captions/` (new):
  - `CaptionsPanel.tsx`: the *Captions* tab of the left panel (next to *Media*): track picker,
    row list (virtualised when > 200 rows), header with *Auto captions...*, *Import...*,
    *Export...* and the position slider; rows with timecode inputs (`trim_clip` commit), text
    field (shares `features/text/useTextGesture.ts`), split / merge / delete.
  - `TranscriptionDialog.tsx`: language, model (from `list_speech_models`), preset, consent step,
    progress (from `job-progress` via the existing `jobSync`), cancel (`cancel_job`), error keys.
  - `presets.ts`: 4-6 caption presets as `TextStyle` values (e.g. *Clean* white + soft shadow,
    *Bold outline* white with black stroke, *Box* white on a dark background, *Yellow karaoke*
    with highlight on, *Shorts pop* Anton/Montserrat Black upper case with highlight box). Bundled
    fonts only (`text.md` §12). Names are i18n keys in `ui/src/i18n`.
  - `languages.ts`: the offered codes (`auto`, `pl`, `en`, `de`, `es`, `fr`, `it`, `uk`, `cs`,
    ...); display names via `Intl.DisplayNames` in the UI locale (no Rust text).
  - `captionSync.ts`: `transcription-report` -> toast, open the panel on the new track.
- `features/inspector/`: for caption clips, the *Apply to all captions on this track* switch, the
  preset row, and the *Highlight spoken word* section (`TextStyleValue.highlight`) in
  `TextStyleSections.tsx`; registry entry for caption-track text clips (same sections as text).
- `features/timeline/`: caption tracks get their own header icon and clip colour; text clips on
  them show their text; `TrackKind.caption` in the track menus (*Add caption track* is not
  offered: caption tracks come from transcription and import).
- `features/editor/`: menu items *Auto captions...*, *Import subtitles...*, *Export subtitles...*;
  `Ctrl+M` (merge, captions panel only), `Ctrl+Shift+Enter` (split in a caption field); history
  label keys `addCaptions`, `importSubtitles`, `splitCaption`, `mergeCaptions`; error keys
  `network`, `modelRejected`, `invalidSubtitles`; job stage keys.
- `features/export/`: the read-only "Captions: burned in / hidden" line.
- Nothing is drawn over the native preview; the highlight is rendered by the engine.

## 7. Project file

`CURRENT_SCHEMA_VERSION` goes up by one: **6** on today's `main` (task 0630 changes the model in
parallel; whichever lands second takes the next number and renames its fixture). The step is
self-contained, like `text_style_step`:

- `caption_step(value, to)`: for every clip whose `source.kind == "text"`: insert `"words": []`
  when missing, and insert `"highlight"` (a frozen JSON literal `V6_DEFAULT_HIGHLIGHT`:
  `{"enabled": false, "color": "#ffd400ff", "boxEnabled": false, "boxColor": "#e0245eff"}`) into
  its `style` when missing; set `schemaVersion`. `TrackKind::Caption` needs no migration.
- `V5_DEFAULT_TEXT_STYLE` stays as it is (the v5 step keeps producing v5's shape).
- Fixture `crates/app-core/tests/fixtures/project-v7.json`: a caption track with three clips (one
  with words incl. Polish diacritics "Zażółć gęślą jaźń", one without words, one with highlight
  box on), plus a plain text track. Tests: v5 fixture migrates (words empty, highlight default);
  v7 round-trips (load -> save -> load equal).

## 8. Performance budget

| What | Budget | Measured by |
|---|---|---|
| Transcription, 5-min Polish clip, `accurate`, 6-8 core AVX2 desktop | <= 5 min (RTF <= 1) | `cargo test -p speech --test timing -- --ignored` (prints RTF) |
| Same, `fast` | <= 90 s | same test with `CUTFRAME_SPEECH_MODEL=fast` |
| Speech audio mix, 5 min of timeline | <= 5 s | logged by the job (`extractingAudio` duration) |
| Karaoke during playback, 1080p30, 4 tracks + caption track, highlight + box + stroke | no dropped frames (one re-raster per word change, <= 4 ms release) | playback counters, `text_timing` test with a span |
| UI while transcribing | timeline drag and playback at 1080p30 stay smooth (below-normal thread, <= 8 whisper threads) | manual check in `pnpm dev` |
| `AddCaptions` with 1 000 captions | <= 50 ms on the main thread (one validate) | `app-core` test with a timer assertion in release, ignored in debug |
| `project-changed` with 1 000 captions (about 750 words per 5 min) | serialised state <= 1 MB | `app-core` test on the serialised size |

## 9. Test plan

**`app-core`** (`cargo test -p app-core`):
- Validation: words out of order, overlapping, outside the clip, off a char boundary, empty
  range, past `content.len()`, too many; text sources valid on caption tracks; media/colour clips
  rejected on caption tracks.
- `retime_words`: same token count keeps times; changed count spreads by chars (sum of durations
  = span, contiguous); empty words stay empty; empty text -> empty; proptest: result always
  valid for the clip.
- `segment`: each of the five break rules; a word longer than `max_chars`; hold capped at the
  next start; proptest: lines sorted, non-overlapping, every word in exactly one line, every
  line valid as a `NewCaption`.
- `AddCaptions`: frame rounding, overlap repair, empty lines dropped, words shifted with the
  rounding, new track at the top of the overlay section, both labels, undo removes track and clips,
  redo recreates the same ids.
- `SplitCaption`: with and without words, caret at word boundaries and inside a word, trimmed
  whitespace, `at` = 0 / len / non-boundary rejected, halves < 1 frame rejected, locked track.
- `MergeCaptions`: two and three clips with gaps, mixed words / no words, non-consecutive and
  cross-track rejected, too long rejected; undo.
- `SplitClips` / trims on clips with words: §3.3 partition and clamping; proptest: any sequence of
  split, trim and `SetText` on a captioned clip leaves a valid project.
- `SetTextStyle::Highlight`; `SetText` gesture re-timing deterministic across updates.
- Subtitles: SRT tolerant parsing (BOM, CRLF, no index, `.` ms, tags, bad block skipped);
  ASS events, `\N`, override stripping, `\k` words, style mapping (colours `&HAABBGGRR`, bold,
  outline, BorderStyle 3); LRC multiple tags, offset, last-line default; `decode` UTF-8 / UTF-16
  / Windows-1250 ("Zażółć" in cp1250 bytes); round trip `parse_srt(write_srt(track))` equals the
  track's captions at ms precision (proptest); TXT output. Fixtures under
  `crates/app-core/tests/fixtures/subtitles/` (hand-written, Polish text).
- Serialisation: migration v6 -> v7 and the v7 fixture round trip.

**`engine`:**
- Plan: a caption clip with words and highlight emits the right span at times before, inside,
  between and after words; no span when disabled or without words; hidden caption track emits no
  layer; insta snapshot of a caption frame.
- Raster: golden `tests/golden/text/karaoke.png` ("Zażółć gęślą jaźń", second word highlighted
  with fill + box, stroke on); `measure` equal with and without the span; span background draws
  only behind the span (pixel probe).
- `mix_speech_audio`: a 1 kHz tone fixture at 48 kHz stereo comes out at 16 kHz mono with the
  right length (`samples = duration x 16000`, +-1) and frequency (zero-crossing count).

**`speech`:**
- `group_tokens` unit tests: leading-space word starts, a Polish letter split across two tokens
  ("ż" as two byte tokens) decodes correctly, special tokens skipped, end = next start.
- Ignored integration test `transcribe_polish` (needs `CUTFRAME_WHISPER_MODEL=<path to model>`):
  transcribes `crates/speech/tests/fixtures/pl-speech.opus` (about 10 s); asserts >= 80 % of the
  expected words found (case- and punctuation-insensitive), words monotonic and inside the clip,
  first word start within 0.5 s of the known onset. **Fixture source:** the author records the
  sentence list in `crates/speech/tests/fixtures/README.md` (e.g. "Zażółć gęślą jaźń. Dzisiaj
  pokażę wam, jak szybko zmontować film.") and commits it under CC0-1.0 (stated in the README),
  encoded with the pinned FFmpeg (`-c:a libopus -b:a 24k -ac 1`, about 30 KB). A Common Voice
  Polish clip (CC0) is an acceptable substitute; no TTS output (licence terms vary).
- Ignored `timing` test: the same with a 5-minute clip assembled by repeating the fixture (or a
  local file from `CUTFRAME_SPEECH_CLIP`), prints the real-time factor.

**`src-tauri`:** `TranscriptionSlot` (busy, cleared on every path); download resume against a
local test HTTP server (`tiny_http` dev-dependency is not added: use `std::net::TcpListener`
with a hand-written range response), hash mismatch deletes the part file; job with a fake
transcriber (trait seam in `speech.rs`) applies one `addCaptions` entry, a replaced project
finishes `cancelled`; error kinds serialise as `network`, `modelRejected`, `invalidSubtitles`.

**`ui`** (Vitest): captions panel rows from a project fixture, timecode input sends `trim_clip`
commit with flicks, split sends the caret's **UTF-8 byte** offset (the UI converts from UTF-16
with `TextEncoder`), merge selection rules, batch styling sends every clip id of the track, preset
sends `Style`, highlight section sends `Highlight`; transcription dialog: consent shown only when
not downloaded, progress per stage, cancel, `busy` disables start, error keys translated.

**devops:** `cargo deny --all-features check` with the new crates; CI build with CMake on PATH;
the installer smoke test is unchanged (no new files installed).

## 10. Task breakdown

**backend** (in order, each reviewable alone):
1. **Spike (ADR-0011):** `crates/speech` with `whisper-rs` 0.16 (default features), `.cargo/config.toml`
   `[env]` with the `GGML_*` flags; build on this machine (CMake on PATH or `CMAKE` set, existing
   `LIBCLANG_PATH`), transcribe the Polish fixture with both models in an ignored test, record
   build time, RTF, word timing quality, and the pinned Hugging Face commit for both URLs.
   `cargo deny --all-features check` passes. If the build fails irreparably, stop and report
   (fallback in ADR-0011: CLI sidecar).
2. **`app-core` model:** `TrackKind::Caption` (every `match` on track kinds: sections, lanes,
   clipboard, names, validation), `ClipSource::Text.words`, `CaptionWord`, `TextHighlight`,
   `TextStyleValue::Highlight`, validation, `caption_step` + fixture + tests.
3. **`app-core` edits:** `captions.rs` helpers (`tokens`, `retime_words`, `spread_words`,
   `segment`), `SetText` re-timing, `retime_keyframes` word clamping, `split_clip` partition,
   `AddCaptions`, `SplitCaption`, `MergeCaptions`, history labels; tests and proptests.
4. **`app-core` subtitles:** `subtitles.rs` (decode, SRT/ASS/LRC parse, SRT/TXT write) + fixtures.
5. **`engine`:** `FillSpan.background`, the box drawing and margin rule, the karaoke span in the
   plan, `TrackKind::Caption` in the plan; golden + plan tests. `engine::speech::mix_speech_audio`
   + test.
6. **`speech` crate:** `Transcriber`, `group_tokens`, model table, CPU check; unit tests;
   ignored integration and timing tests.
7. **`src-tauri`:** `TranscriptionSlot`, download (reqwest, resume, SHA-256), the job, new
   `JobStage`s, error kinds, `TranscriptionReport` event, the commands of §4, quit cancels the
   job; `pnpm bindings`; tell frontend what changed. Update `docs/architecture/` (00 new crate,
   02 model, 03 commands, 04 migration, 05 IPC, 07 karaoke span) and the F3.01-F3.06 rows of
   `docs/feature-catalog.md`.

**devops** (after backend 1, can run in parallel with 2-6):
- `scripts/` setup / docs: CMake check (VS Build Tools' CMake or `winget install Kitware.CMake`),
  `CMAKE` hint in the README's dev setup; CI (`ci.yml`, `release.yml`): confirm CMake on
  `windows-latest` PATH and that the `GGML_*` env from `.cargo/config.toml` applies; cache stays
  effective (whisper.cpp builds once per cache key).
- `scripts/gen-licenses.mjs`: extra entry for whisper.cpp / ggml (MIT); credit OpenAI Whisper
  weights (MIT, downloaded at runtime) in the About licences.
- Content-Security / capability check: no webview permission changes (downloads happen in Rust).

**frontend** (after backend 7): `features/captions/` (panel, dialog, presets, languages, sync),
inspector caption additions, timeline caption-track look, menus and shortcuts, export dialog line,
i18n `en` + `pl`; Vitest per §9; feature-catalog evidence notes for the UI parts.

## Risks

- **whisper.cpp build on Windows** (CMake, MSVC flags, bindgen version drift): the spike is
  first; the CLI sidecar is the documented fallback.
- **Hallucinated text on music or silence:** mute music tracks before transcribing (the dialog
  says so), `no_speech` filter, and the editor for fixes.
- **Word timing accuracy** (+-100-200 ms) makes the highlight lead or lag slightly; acceptable
  for a hobby editor, retiming lines fixes gross errors.
- **Large downloads** fail on bad networks: resume and a clear `network` error; the `fast` model is
  half the size.
- **Byte offsets in the UI:** JavaScript strings are UTF-16; the only place the UI sends a byte
  offset is `split_caption` (`TextEncoder` conversion, tested with Polish and emoji text).

## As built (task 0710 backend, 2026-11-30)

- **Spike (ADR-0011 §2):** `whisper-rs` 0.16 builds on the dev machine. Two build fixes live in
  `.cargo/config.toml` next to the `GGML_*` flags:
  - The `cmake` crate's Visual Studio generator path overwrites `CMAKE_<LANG>_FLAGS_<CONFIG>` with
    flags that have no optimisation level, so whisper.cpp compiled **without `/O2`** (the small
    model's encoder took 20 s per 30 s window instead of 2.4 s). `CMAKE_{C,CXX}_FLAGS_RELEASE` and
    `_RELWITHDEBINFO` are now set explicitly (`/MD /O2 /Ob2 /DNDEBUG`, `/Ob1` for RelWithDebInfo);
    whisper-rs-sys forwards every `CMAKE_*` variable and a defined variable is not replaced.
  - With Visual Studio 18 installed, `cmake` must be the VS 18 bundled CMake (4.x): the VS 2022
    Build Tools' CMake 3.31 does not know the "Visual Studio 18 2026" generator that the `cmake`
    crate picks. CI (`windows-latest`, VS 2022) is unaffected.
  - Cold build of `whisper-rs-sys` + `speech`: about 26 s (dev) / 34 s (release) on the
    i7-12700H dev machine; incremental builds skip it.
- **Model pin:** `speech::MODEL_REPO_COMMIT = 5359861c739e955e79d9a303bcbc70fb988958b1`; its LFS
  pointers carry exactly the sizes and SHA-256 of ADR-0011 §3 (checked against the Hugging Face API;
  the `fast` file was downloaded and its hash verified).
- **Measured** (`fast` model, release, i7-12700H, 8 whisper threads): load 0.22 s; a 30 s window
  encodes in 2.4 s; 5 s of silence with language detection 4.9 s (detect + encode + fallback
  decodes); a cancel before the start returns after one encoder pass (~2.5 s; whisper polls the
  abort callback between graph computations). Polish speech quality, word timing and the 5-minute
  real-time factor are **not measured**: no Polish speech fixture exists yet (the author records the
  CC0 clip in `crates/speech/tests/fixtures/README.md`); `cargo test -p speech --release --test
  transcribe -- --ignored` runs them once it is there (`CUTFRAME_WHISPER_MODEL`,
  optional `CUTFRAME_SPEECH_CLIP`).
- **Speech mix** (`engine::speech::mix_speech_audio`): the export mixer asked for 16 kHz stereo (the
  readers resample with `swresample` to the rate they are asked for), downmixed `(l + r) / 2`; no
  extra resampler.
- **`whisper-rs` features:** `raw-api` (the progress callback's C types) and `tracing_backend`
  (whisper.cpp's logs go to `tracing`). The safe abort-callback wrapper of 0.16 casts its user data
  to the wrong type, so `speech` installs its own `extern "C"` callbacks over `&AtomicBool` and
  `&mut dyn FnMut(f32)` that live on the stack for the duration of `full`.
- **Shell module** is `src-tauri/src/captions.rs` (not `speech.rs`: a local module named like the
  `speech` crate would make `speech::` paths ambiguous). `Recogniser` + `LoadModel` are the test
  seam; `TranscriptionEnv { url, cpu_supported }` let tests use a local server and skip the CPU
  check. A model counts as downloaded when the final file has the right size (the hash is checked
  once, before the rename).
- **Deviations:** `subtitles::parse` takes no `canvas_height` (ASS `Fontsize / PlayResY` is already
  a canvas fraction; `PlayResY` defaults to 288). `SplitCaption` assigns words by byte (a word that
  starts before `at` stays left) rather than by the §3.3 time rule, and the right half's name is its
  first line. `AddCaptions` keeps a word's timeline time when rounding moves a line start (words shift
  by the rounding delta and are clamped). `group_tokens` ends a word at the next word's start or the
  segment end (as specified), so pauses inside one whisper segment are not visible to `segment`.
  LRC tags with an unknown key that is not a time (e.g. `[xx:10.00]`) count as skipped lines;
  metadata keys are a fixed list (`ar al ti au by length re ve tool la #`, `offset`).
- **Not done here:** the `AddCaptions` 1 000-caption timing assertion (only the serialised-size check
  exists), the `text_timing` span variant, an insta snapshot of a caption plan (the plan test checks
  the span at each time instead).

- **Devops (build):** whisper-rs-sys builds whisper.cpp with the CMake the `cmake` crate picks (`CMAKE`, else `cmake.exe` on PATH, else the one bundled with the newest Visual Studio IDE) and the newest VS generator; nothing machine-specific is in the repo. `pnpm check:toolchain` (`scripts/check-toolchain.ps1`, also run by `setup:ffmpeg` and both workflows) checks that the chosen CMake knows the generator and prints the fix. whisper.cpp, ggml and the Whisper weights are listed by `gen-licenses.mjs`.

- **Rebase onto task 0630 (2026-11-30):** 0630 took schema v6 (markers, clip colour), so `caption_step` is the v6 → v7 step (`V7_DEFAULT_HIGHLIGHT`, fixture `project-v7.json`); the ADR became ADR-0011 because ADR-0010 is macOS. On macOS the four `CMAKE_*_FLAGS_*` variables are set to clang flags by the CI job and `.ffmpeg/env.sh`, because `.cargo/config.toml` `[env]` (MSVC flags) cannot be limited to Windows; not verified on a Mac.
