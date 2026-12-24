# Design: speech tools (silence removal, transcript editing, filler words, text to speech)

- **Status:** Proposed (task 0720). After implementation this file is a record, not a spec.
- **Date:** 2026-12-24
- **Features:** F3.09 text to speech, F3.10 transcript editing, F3.11 filler words, F3.12 silence
  removal. Audited 2026-12-24: none of them exists in the code.
- **Builds on:** `captions.md` (caption tracks, word timings), `timeline-editing.md` §3.5, §3.7, §4.4
  (links, following, split), `audio-basics.md` §5.4-5.6 (generated media, voiceover job),
  `compound-group-speed-curves.md` (open timeline path); ADR-0003, 0004, 0006, 0011.
- **No ADR and no schema change:** no new model fields, no new core dependency (only features of
  the `windows` crate), no change to threading.

## Decisions

| Topic | Decision | Rejected (why) |
|---|---|---|
| Cutting | One command, `RemoveTimeRanges`, for silences, words and fillers | A `Batch` of split + ripple delete per range (a project clone and a validation per range; A/V sync depends on the order) |
| Sync | Every cut clip moves by the same function `map(t)` of timeline time | Per-track ripple (J/L cuts and detached sound drift) |
| Cut scope | Whole tracks, closed over links (§3.2) | Single linked clips (a linked clip shifts while its unlinked neighbour stays: overlap) |
| Other clips | Follow by the same `map(t)` and are trimmed where they would overlap (§3.4) | `follow_main` (wrong for these cuts, see §3.4) |
| Silence | Energy envelope, detected live in Rust | A VAD model (another download; energy is enough for a talking head) |
| Transcript | The caption track with word timings | A separate transcript object (schema change, two copies to keep in step) |
| Fillers in the transcript | Optional `keepFillers` setting with an initial prompt, default off (§4.5) | Always on (changes ordinary captions) |
| Review | Panel modes, non-modal | A dialog (hides the preview and blocks seeking) |
| Voices | OS voices, offline | Online or AI voices (privacy, cost, licence) |

## 1. Goal and non-goals

The user can remove the pauses of a talking-head recording after reviewing them; cut the video by
deleting words in its transcript; find and remove filler words; and turn titles or captions into
spoken clips. Each action is **one undo step** and keeps picture and sound in sync.

**Non-goals:** shortening pauses to a fixed length, speeding silences up, detecting breaths, cutting
several speech tracks independently, moving text by drag in the transcript, a word-timing editor,
filler lists for other languages or edited by the user, online or AI voices, voice cloning,
re-synthesis when the text changes, SSML. The MCP tools are separate tasks (0990-1010).

## 2. User flow

The *Captions* tab gets a mode switch **Lines | Transcript | Silences**. *Lines* is today's panel.
*Transcript* and *Silences* share two controls: **Speech track** (a select) and **Also cut the
picture** (a checkbox, default on; checked and disabled when the choice forces it, §3.2).

- **Silences.** *Analyse* runs a job (progress, *Cancel*). Then: threshold (dB; starts at the
  suggestion), minimum length (default 500 ms), padding (default 100 ms), and a list of pauses, all
  checked, with start and length. Sliders update the list live. A click on a row seeks 1 s before the
  pause. The timeline shades the checked ranges. *Remove N pauses (saves 1:23)* applies them.
  When the project's sound changed since the analysis, the list greys out with *Analyse again*.
- **Transcript.** The words of the chosen caption track as flowing text, one paragraph per caption
  line. Click: seek and select the word. Drag or `Shift`+click: select a run. `Shift`+arrows extend
  it. `Delete` / `Backspace` or *Cut selection*: cut. `Escape`: clear. The spoken word is highlighted
  while playing. Tokens without timing are dimmed and cannot be selected. Without a caption track with
  timings: a hint and *Transcribe...*, which opens the Auto captions dialog with *Keep filler words*
  on; also the hint "hide the track to keep it out of the video".
- **Filler words.** A button in *Transcript* opens a list in the same panel with a language select
  (Polish / English; default: the UI locale). Group *Sounds* is checked; group *Phrases* is not
  ("often real words: check them"). Rows show the match in its context; a click seeks. *Remove N*.
- **Text to speech.** With title or caption clips selected: the inspector section *Read aloud* or the
  clip menu entry *Read aloud...* (which reveals that section): voice, rate (0.5-2x), *Create speech*.
  A toast reports the number of clips and how many overlap the next line.

Undo reverts each action in one step: `removeSilences`, `cutWords`, `removeFillerWords`,
`textToSpeech`. New shortcuts are local to the panel (`data-shortcut-scope="captions"`).

## 3. Cutting: `RemoveTimeRanges` (`app-core`, `command/remove_ranges.rs`)

### 3.1 Types

```rust
// time.rs
/// A half-open span of timeline time, `start < end`. IPC type.
pub struct TimeRange { pub start: Time, pub end: Time }

// transcript.rs (new)
/// Word `index` of `words` of the caption clip `clip`. IPC type.
pub struct WordRef { pub clip: ClipId, pub index: u32 }

// command/remove_ranges.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutKind { Silences, Words, Fillers }   // picks the HistoryLabel only

pub struct RemoveTimeRanges { /* inputs, IdPool<ClipId>, IdPool<LinkId>, previous: Option<Vec<Track>> */ }
impl RemoveTimeRanges {
    pub fn new(ranges: Vec<TimeRange>, tracks: Vec<TrackId>, words: Vec<WordRef>, kind: CutKind) -> Self;
}

/// `tracks` closed over links (§3.2), in track order. `TrackNotFound` for an unknown id.
pub fn cut_scope(project: &Project, tracks: &[TrackId]) -> Result<Vec<TrackId>, CommandError>;
```

`HistoryLabel` gains `RemoveSilences`, `CutWords`, `RemoveFillerWords`, `TextToSpeech`.

### 3.2 Scope

The input is the speech track, plus the main track when the picture is cut too. `cut_scope` adds, to a
fixpoint, every track that holds a clip linked to a clip on a scope track (links only, not user
groups). Caption tracks are never in the scope and never extend it, even when a caption is linked.

Consequences: a linked J/L pair is cut on both tracks at the same times; two scoped clips never
collide, since all clips of a scope track use one monotone map; a voiceover linked to a picture clip
**forces** the main track in. An unlinked clip that shares a track with linked sound is cut too; it
stays in sync with the picture.

### 3.3 Algorithm

All steps work on one copy of the project; only a valid result is swapped in.

1. **Check.** Unknown track, clip or word index: `TrackNotFound`, `ClipNotFound`, `InvalidValue`. A
   scope track that is locked, or a caption track that is locked and holds a listed word:
   `TrackLocked`. A range with `start >= end`: `InvalidValue`.
2. **Normalise.** Clamp to `0..=project.duration()`, round each edge to the **nearest** project frame,
   drop empty ranges, sort, merge touching ones.
3. **Absorb slivers.** For each scoped clip, a kept part shorter than one frame that touches a range
   joins it; merge; repeat until nothing changes. (Ranges only grow and are bounded, so this ends.)
   A clip no range touches is left alone however short it is. Edges then lie on the frame grid or
   on a clip edge.
4. `map(t) = t - (length of the ranges before t)`; inside a range, `t` counts as the range start.
   Prefix sums + binary search. Properties used below: monotone; `map(b) - map(a) <= b - a`.
5. **Cut the scoped clips.** Per clip, walk the range edges strictly inside it in order and call the
   existing `split_clip(&mut current, edge, ids.take(), has_timed_source)`; pass each right half on as
   `current`. Drop parts inside a range. Survivors: `start = map(start)`. `split_clip` already handles
   speed, curves, reverse, keyframes, fades, markers, animations and compounds.
   - A **segment** is a maximal kept span between ranges. Parts of an old link in segment `k` share
     one link per `(old link, k)`; the lowest surviving segment keeps the old link id. Parts keep
     their user group.
   - **No clicks:** at every new cut edge a part with `audio` gets a 5 ms fade (`CUT_FADE`; the split
     cleared the old one there), limited to half the part. Outer edges keep their own fades,
     shortened only where they would not leave room for it.
   - The first part keeps the clip id. When it is dropped, that id is gone from the project.
6. **Captions** (§3.5) on unlocked caption tracks, always, whatever the scope.
7. **Other clips** (§3.4), only when the main track is in the scope.
8. `normalize_links`, `remove_emptied_tracks(before, after)`, `finish_tracks` (groups, transitions,
   validation) once.

The magnetic main track stays contiguous from 0 without `repack_main`: its clips were contiguous and
`map` closes exactly what was removed. On a non-magnetic main track, gaps outside the ranges stay.

**Errors for the whole edit:** no range left after step 2 and no word listed: `NothingToEdit`. No clip
left on the scope tracks: `InvalidValue`. Words listed but no range left (zero-length words): only
the text changes, which is a valid edit. A result equal to the old tracks (ranges only behind every
clip that could move): `NothingToEdit`, so no empty history entry appears.

**Project markers do not move.** `DeleteClips` with ripple does not touch `Project.markers` either
(`command/cut.rs`), so this follows the existing rule. Clip markers follow their part.

**Redo** gives the same ids: both pools are rewound at the start of `apply`, `split_clip` ids are taken
in track, clip, edge order (dropped parts consume an id too), and effect and nested ids derive from
the clip id.

### 3.4 Clips outside the scope

`follow_main` does not fit these cuts:
- it returns early when the main track is empty, so a voiceover-only project would lose sync;
- after the end of the main track it shifts by the change of the main end only, so a sticker over the
  tail of a longer voiceover would not follow cuts made there;
- in a main-track gap it shifts by the next clip's delta, also for a cut that lies *after* the
  follower;
- it moves a colliding follower to another track. Two adjacent titles with a cut under the first one
  would end up shown on top of each other, and hundreds of cuts would create many tracks.

So the command uses its own rule, on unlocked tracks outside the scope (caption tracks excluded):

1. A clip wholly inside one range is deleted (as `delete_inside`). A link group outside the scope is
   deleted only when all its members lie inside one range.
2. Otherwise `start' = map(start)` and the duration is kept. A link group moves as a unit by the delta
   of its earliest member, so its own sync holds. A group with a member on a locked track stays
   where it is, as in `follow_main`. Captions are not part of these groups.
3. Let `old_end` be the last end of any scoped clip and `new_end = map(old_end)`. A clip that ended at
   or before `old_end` and would now end after `new_end` is trimmed to `new_end`. A clip that already
   outlasted `old_end` keeps its length.
4. Per track, in order of `start'` (ties: old start, then id), a clip that overlaps the next one is
   trimmed to the next one's `start'`.
5. A clip left shorter than one frame is dropped.

Trimming sets `source = sub_source(0, new)` for timed sources, then the duration, then calls
`retime_keyframes(clip, Time::ZERO)`. Locked tracks do not change. No clip changes track and no track
is created. For cuts under a main clip, step 2 gives the same start as `follow_main`.

### 3.5 Captions

Per caption `c` (never split), with `R` the final ranges:
- `start' = map(start)`, `end' = map(end)`; word times are `map(start + w) - start'`. Keyframes and
  clip markers go through the same function (`Animated::map_times`, as `remap_keyframes` does).
- **Removed words:** the listed ones, plus each word with `start < end` that lies wholly inside one of
  the **requested** ranges (before rounding and absorbing, so a neighbour is never lost to rounding).
  A word only partly inside keeps its text: whisper ends a word where the next one starts, so a pause
  usually lies inside a word.
- A caption shorter than one frame, or one whose words were removed and whose text is then blank, is
  dropped. Captions without word timings (imported SRT) keep their text and only change times.

```rust
// captions.rs
/// `content` without the words flagged in `remove` (same length as `words`). Between two kept words
/// around a removed run one whitespace run stays (the first); whitespace left at either end goes.
/// Kept words and spans get their new byte ranges (spans: `slice_spans` per kept piece, `concat_spans`).
pub fn remove_words(content: &str, words: &[CaptionWord], spans: &[TextSpan], remove: &[bool])
    -> (String, Vec<CaptionWord>, Vec<TextSpan>);
```

## 4. Finding what to cut

### 4.1 Speech tracks (`app-core`, `silence.rs`)

```rust
pub struct SpeechTrack {            // IPC type
    pub track: TrackId,
    /// The main track is always in this track's cut scope (it is the main track, or is linked to it).
    pub forces_main: bool,
    pub is_default: bool,
}
pub fn speech_tracks(project: &Project) -> Vec<SpeechTrack>;
/// The clips heard for `track`: its own audible clips, and the audible clips linked to its clips.
pub fn speech_clips(project: &Project, track: TrackId) -> Vec<ClipId>;
```

Audible: `clip.audio.is_some()`, and the track is not muted and has `volume > 0`. `speech_tracks` lists
the video and audio tracks with at least one speech clip (not a title track linked to sound). The default is the main track if listed, else the topmost
audio track, else the first listed. With detached sound, the main track still qualifies through links.

### 4.2 Envelope (`engine::speech`)

The mix loop of `mix_speech_audio` moves into a block function; the old function collects its blocks.

```rust
pub fn speech_blocks(project: &Project, cancel: &AtomicBool, progress: &mut dyn FnMut(u64, u64),
    sink: &mut dyn FnMut(&[f32])) -> Result<(), Cancelled>;
/// RMS in dBFS per 10 ms window (160 samples), floored at -90; the last window may be short.
pub fn speech_envelope(project: &Project, cancel: &AtomicBool, progress: &mut dyn FnMut(u64, u64))
    -> Result<Vec<f32>, Cancelled>;
```

The job passes a copy of the project that holds only the speech clips, with `master_volume` and track
volumes at 1. Clip volume and fades stay. One hour is 360 000 values (1.4 MB); samples are not kept.

### 4.3 Detection (`app-core`, `silence.rs`, pure)

```rust
pub const ENVELOPE_WINDOW: Time;                                     // 10 ms = 7_056_000 flicks
pub struct SilenceSettings { pub threshold_db: f32, pub min_silence: Time, pub padding: Time }  // IPC
/// `covered`: sorted, merged spans of the speech clips.
pub fn detect_silences(envelope: &[f32], covered: &[TimeRange], settings: &SilenceSettings,
    frame_rate: FrameRate) -> Vec<TimeRange>;
pub fn suggest_threshold(envelope: &[f32], covered: &[TimeRange]) -> f32;
```

Ranges: threshold -80..=-10 dB, minimum 100 ms..=10 s, padding 0..=1 s; outside: `invalidEdit`.

1. A window is loud when its level is above the threshold.
2. A loud run shorter than 60 ms counts as quiet when the quiet runs on **both** sides last at least
   100 ms. The second condition keeps the burst of a final "k" or "t", which follows a short closure.
3. Quiet runs are intersected with `covered`. Time without a speech clip is never a silence. Touching
   clips form one span, so a pause can run across a cut.
4. Spans shorter than `min_silence` go. The test is on the pause itself, before padding.
5. `padding` is taken off each side that borders a loud window, not off a side at the edge of a span.
6. Edges round **inward** to the frame grid; spans without a full frame go.

**Suggestion:** over covered windows above -90 dB, `noise` = 10th and `speech` = 90th percentile. If
`speech - noise >= 10`: `noise + 0.25 * (speech - noise)`, else `speech - 20`. Clamped to -60..=-25,
rounded to 1 dB; -45 without such windows.

**Tuned (2026-12-24)** on five Windows voices (Paulina, Adam, David, Zira, Mark), four sentences each
with pauses of 0.7, 1.5 and 0.6 s between them, at full level and at -14 dB, over white noise at -70,
-55 and -45 dBFS (30 cases, minimum pause 0.5 s). With the factor 0.25 every inserted pause was found
(plus the natural one between two sentences read together), 78 of 90 with both edges within 120 ms;
the others are longer because a soft word end lies below the noise. With 100 ms padding no audible
speech (10 ms windows above -50 dBFS and 3 dB over the noise) was cut; without padding up to 70 ms per
case. The first guess, 0.35, cut up to 40 ms even with padding. Not tested: real rooms, where noise
varies more and breaths fill the pauses.

### 4.4 Words and fillers (`app-core`, `transcript.rs`, `fillers.rs`, pure)

```rust
/// Time to cut for `words` (any order, duplicates fine). All must be on one caption track.
pub fn word_ranges(project: &Project, words: &[WordRef]) -> Result<Vec<TimeRange>, CommandError>;

pub enum FillerLanguage { Pl, En }                                   // IPC
pub enum FillerTier { Sound, Phrase }                                // IPC
pub struct FillerMatch { pub words: Vec<WordRef>, pub text: String, pub start: Time, pub end: Time,
                         pub tier: FillerTier }                      // IPC, in time order
pub fn find_fillers(track: &Track, language: FillerLanguage) -> Vec<FillerMatch>;
```

`word_ranges` numbers all words of the track in time order across its captions. A run of consecutive
selected words is one range, from the first start to the last end, gaps and line breaks included. An
empty range (zero-length word) is left out; the word still goes to the command as a listed word.
A caption without word timings ends a run: the words around it are not neighbours, so its speech is
never cut along unseen. No words at all: `InvalidValue`.

Matching normalises each word: lowercase, then strip non-alphanumeric characters at both ends.

- **Sounds** compare the word with repeated letters collapsed, plus a minimum length in characters:

  | Language | Collapsed form and minimum length |
  |---|---|
  | both | `m` 3, `hm` 2, `mhm` 3, `chm` 3, `ehm` 3, `um` 3 (English: 2) |
  | Polish | `y` 1, `e` 2, `ym` 2, `em` 3, `yhm` 3 |
  | English | `uh` 2, `uhm` 3, `erm` 3, and exactly `er` |

  A hyphenated word ("er-um", "y-y") matches when every part does; there `y` and `e` need only one
  letter. **Never `hum`**: it is a real word, although whisper sometimes writes "hmm" that way (§4.5).
  "mm" is left out because it also means millimetres.
- **Phrases**, exact words. Polish: `znaczy`, `to znaczy`, `wiesz`, `jakby`, `tak jakby`, `w sensie`,
  `no`, `po prostu`, `generalnie`, `w zasadzie`. English: `like`, `you know`, `i mean`, `basically`,
  `actually`, `sort of`, `kind of`, `literally`.
- At each word the longest phrase wins and matches never overlap. A phrase may cross a caption line
  but not a word that ends with `.`, `?` or `!`.

### 4.5 Keeping fillers in the transcript

`TranscriptionSettings` gains `keep_fillers: bool`, **default off**. When on, `Transcriber::transcribe`
gets `initial_prompt: Option<&str>`, a fixed text per language:

| Language | Prompt |
|---|---|
| `pl` | `Yyy, no więc, eee, tak, hmm, yyy, znaczy, mmm.` |
| `en` | `Um, so, uh, yeah, hmm, er, like, umm.` |

It applies only to an explicit `pl` or `en`; the dialog disables the switch for *Auto* and other
languages, and Rust ignores it there. The dialog opened from *Transcribe...* in the Transcript view
starts with it on; from every other entry point it starts off.

**Measured (2026-12-24):** four Windows voices (Paulina, Adam, Zira, David) each read a sentence with
6 fillers; whisper.cpp `medium`, greedy, with and without the prompt (8 runs).

| | Fillers kept | Spelling |
|---|---|---|
| Without prompt | all | changed: "yyy" as "eee"; "hmm" as "chm", "hum" or "um" |
| With prompt | all | right: "hmm", "yyy"; English "umm", once "er-um" |

So the prompt is shown to help the **spelling**, which the matcher depends on. It is **not** shown to
keep more fillers.

**Not measured:** real speech, where whisper often drops fillers (synthetic voices say them as clear
words; no real recording was available); the models the app ships (large-v3-turbo, small); long
recordings. `whisper-rs` 0.16 has no safe setter for `carry_initial_prompt`, so the effect may fade
after the first 30 s windows. The UI must not promise that every filler is found.

## 5. IPC changes

```rust
// Cutting. Synchronous, main thread, one undo step each.
#[tauri::command] pub fn get_speech_tracks(state) -> Vec<SpeechTrack>;
#[tauri::command] pub fn cut_words(app, state, words: Vec<WordRef>, speech_track: TrackId,
    cut_main: bool, fillers: bool) -> Result<(), IpcError>;          // fillers: the label only
#[tauri::command] pub fn find_filler_words(state, track: TrackId, language: FillerLanguage)
    -> Result<Vec<FillerMatch>, IpcError>;

// Silences.
#[tauri::command] pub fn start_silence_analysis(state, track: TrackId) -> Result<JobId, IpcError>;
#[tauri::command] pub fn detect_silences(state, settings: SilenceSettings) -> Result<Vec<TimeRange>, IpcError>;
#[tauri::command] pub fn remove_silences(app, state, ranges: Vec<TimeRange>, cut_main: bool)
    -> Result<(), IpcError>;                                         // track: the analysed one
#[derive(Event)] pub struct SilenceAnalysisReport { pub job_id: JobId, pub track: TrackId,
    pub suggested_threshold_db: f32 }                                // success, before job-finished

// Text to speech.
pub struct VoiceInfo { pub id: String, pub name: String, /** BCP 47 */ pub language: String }
#[tauri::command] pub async fn list_voices() -> Result<Vec<VoiceInfo>, IpcError>;   // spawn_blocking
#[tauri::command] pub async fn start_text_to_speech(app, state, clips: Vec<ClipId>, voice: String, rate: f32)
    -> Result<JobId, IpcError>;
#[derive(Event)] pub struct TextToSpeechReport { pub job_id: JobId, pub clips: Vec<ClipId>,
    /** Texts blank or deleted meanwhile. */ pub skipped: u32,
    /** Speech longer than the time to the next one. */ pub overlapping: u32 }
```

`TranscriptionSettings` gains `keep_fillers` (§4.5). `JobKind` gains `SilenceAnalysis` and
`TextToSpeech`; `JobStage` gains `AnalysingSpeech` (samples done / samples) and `SynthesisingSpeech`
(texts done / texts). `JobHost` gains the two report methods.

`IpcError` gains **`Stale`**: `detect_silences` or `remove_silences` without an analysis that matches
the open project. `CommandError` maps as today.

| Command | Errors |
|---|---|
| `cut_words` | `trackLocked`, `invalidEdit` (no words, unknown word, several caption tracks, everything would go) |
| `find_filler_words` | `invalidEdit` (not a caption track) |
| `start_silence_analysis` | `busy`, `invalidEdit` (no speech clip on the track, timeline over 60 min); job: `cancelled`, `internal` |
| `detect_silences`, `remove_silences` | `stale`, `invalidEdit` (settings or ranges), `trackLocked` (remove) |
| `start_text_to_speech` | `invalidEdit` (no text clip, only blank texts, more than 2 000 clips, rate outside 0.5..=2), `unavailable` (unknown voice, no voices); job: `cancelled`, `io`, `unavailable`, `internal` |

## 6. Shell and engine

### 6.1 Silence analysis (`src-tauri/src/silence.rs`)

`AppState.silence` holds a `JobSlot` and `Mutex<Option<SilenceAnalysis>>`:

```rust
struct SilenceAnalysis { project: Arc<Project>, path: Vec<ClipId>, track: TrackId,
                         envelope: Vec<f32>, covered: Vec<TimeRange> }
```

`SilenceAnalysis` jobs run on their own below-normal thread (limit 1); quit cancels them. The result
replaces the previous one; opening another project clears it. It **matches** the open timeline when
project id, path and frame rate are equal and so are, for every track of `cut_scope(track + main)`,
its clips and whether it is audible (a rename, lock or volume change does not matter). This
replaces a revision check: the revision also grows on media checks and unrelated edits, and after
*Undo* the analysis is valid again. Clips are shared (`Arc`), so comparing is cheap.
`remove_silences` checks this inside its `state.edit` closure, which returns `Ok(None)` for a
mismatch; the handler turns that into `stale`.

### 6.2 Text to speech (`src-tauri/src/tts.rs`, `tts/windows.rs`, `tts/macos.rs`)

```rust
pub trait SpeechSynthesizer {          // made on the job's thread, by a factory that is Send + Sync
    fn voices(&self) -> Result<Vec<VoiceInfo>, TtsError>;
    /// Writes a PCM WAV of `text` to `out`.
    fn synthesize(&mut self, text: &str, voice: &str, rate: f32, out: &Path, cancel: &AtomicBool)
        -> Result<(), TtsError>;
}
```

- **Windows:** `Windows.Media.SpeechSynthesis`; `windows` features `Media_SpeechSynthesis`,
  `Media_Core` (its synthesis methods need it), `Storage_Streams`, `Win32_System_WinRT`. The calling thread runs
  `RoInitialize(RO_INIT_MULTITHREADED)`. `AllVoices` gives the voices; `SetVoice`,
  `Options().SetSpeakingRate(rate)`, `SynthesizeTextToStreamAsync(text).join()`, then a `DataReader`
  copies the stream (already a WAV) to the file. The **text** call, not the SSML one, so `<`, `&` and
  quotes are plain characters.
- **macOS:** `/usr/bin/say -v <name> -r <175 x rate> --file-format=WAVE --data-format=LEI16@22050
  -o <out> -f -` through `Command` (no shell), the text on stdin. The voice must be in the list from
  `say -v ?`. `[[` in the text becomes `[ [`, because `say` reads `[[...]]` as commands. Cancel kills
  the child.
- **Text:** the clip's `content`, control characters except newlines removed, trimmed.
- **No voices:** `list_voices` returns an empty list, also when the class is not available (logged).

**The job** (own below-normal thread, limit 1; a second one queues), like `recorder::start_add`:
1. In the command (async: listing the voices blocks): check the clips; snapshot texts, `OpenTimeline`, `Locations::of`.
2. Per **distinct** text: `reserve_path(dir, "Speech <first 30 chars>", "wav")`, synthesise,
   `probe_file`. Then `plan_assets`: equal audio (same text, or an earlier run) reuses the existing
   media and its new file is deleted. `AddVoiceover` would fail there with `DuplicateMedia`.
3. One `edit_timeline_when_idle` with `AddSpeech`. A clip's start is read **now**, so moves during the
   job are respected; deleted text clips are skipped; none left: `cancelled`.
4. The report, `media_added`, `finish`. Cancel or failure deletes every file of the run and adds
   nothing.

```rust
// app-core command/speech.rs, label textToSpeech
pub struct SpeechClip { pub media: MediaId, pub start: Time, pub name: String }
AddSpeech::new(assets: Vec<MediaAsset>, clips: Vec<SpeechClip>)
```

**Placement:** clips in start order; each goes to the first track **created by this run** where it is
free, else to a new audio track. New tracks go to the top of the audio section and are named
`Speech N`. Existing tracks are never used, so nothing is moved and it cannot fail for lack of space.
Clips on one track never overlap, but long lines can **sound** at the same time; the report counts
them and the toast suggests a faster rate. Clips are not linked to their text.

**Checked (2026-12-24)** with the five Windows voices installed here: a 16 kHz mono WAV the probe reads,
half as long at rate 2, markup characters taken as text. whisper `medium` heard "jaźń", "pokażę" and
"zmontować" from both Polish voices, so Polish letters are spoken.

In the e2e build `CUTFRAME_E2E_FAKE_VOICE` selects a fake that writes a tone (0.1 s per word).

### 6.3 Engine and export

No render-graph, shader or audio-thread change. Preview and export play the result as ordinary clips.

## 7. UI impact

| Where | What |
|---|---|
| `features/captions/CaptionsPanel.tsx` | mode switch; *Lines* moves to its own component unchanged |
| `captions/SpeechScopeFields.tsx`, `speechScope.ts` | speech track select and *Also cut the picture*; from `getSpeechTracks`, asked again on `projectChanged` (`ipc/projectQuery.ts`: at most once per frame, one at a time) |
| `captions/TranscriptView.tsx`, `transcript.ts` (pure) | words from `ProjectView` (UTF-8 byte ranges to UTF-16, one place, tested), selection runs, current word. A memoised paragraph per caption, `content-visibility: auto`; the current word is found by binary search and only its paragraph re-renders |
| `captions/FillerList.tsx` | matches in two groups, checkboxes; asks again on `projectChanged`, ignores matches whose words changed meanwhile; the checked ones are shaded on the timeline like pauses |
| `captions/SilencesView.tsx`, `silenceStore.ts` | job, settings, ranges, unchecked pauses. A pause that overlaps an unchecked one stays unchecked, so a slider step that moves its edges never brings it back. `detectSilences` at most once per frame and one at a time, so answers stay in order; `stale` shows *Analyse again*; after a removal the view says how many pauses went and *Undo* brings the review back |
| `captions/TranscriptionDialog.tsx`, `captionStore.ts` | *Keep filler words* switch; `openTranscriptionDialog({ keepFillers })` |
| `captions/readAloud.ts` | voices, picked voice and rate, the job and its toast |
| `captions/captionSync.ts` | the new job kinds, `silenceAnalysisReport` and `textToSpeechReport` |
| `timeline/renderer.ts`, `cutRanges.ts`, `stores/cutPreviewStore.ts` | `Scene.cutRanges`: a hatched overlay across the lanes over the checked pauses while *Silences* or the filler list is open |
| `inspector/SpeechSection.tsx`, `timeline/menus.ts` | *Read aloud*; menu entry `read-aloud`, shown while the selection has that section (every selected clip or its link group is a title or caption) |
| `i18n` (English and `pl.ts`) | all strings, four history labels, two job kinds, two stages, error `stale` |

Last voice, rate and silence settings live in the stores above for the session. Nothing draws over the
preview. With no voices the section shows: "No voices installed. Add one in Windows Settings → Time &
language → Speech → Manage voices" (macOS: System Settings → Accessibility → Spoken Content).

## 8. Project file

`schemaVersion` does not change: the results are ordinary clips, links and media. No migration, no
fixture.

## 9. Performance budget

| What | Budget | Measured by |
|---|---|---|
| `RemoveTimeRanges`, 600 ranges, 1 h, main + linked audio, 1 200 captions | 50 ms release | ignored `app-core` timing test |
| `detect_silences`, 1 h envelope, one slider step | 10 ms release | same |
| Envelope of 1 h | 60 s; memory independent of length except the envelope | manual, logged |
| Transcript of 10 000 words | no dropped frames while playing | manual |

Measured (2026-12-24, release, the development PC): `RemoveTimeRanges` 3.1 ms;
`detect_silences` 0.35 ms, `suggest_threshold` 2.1 ms (1 h envelope).

The command makes one project copy and one validation, and finds edges by merging sorted lists.
Exception: every part of a **compound** carries a copy of its content, so 600 cuts in a compound with
many clips are slow and grow the file. Accepted: silences are normally cut before combining.

## 10. Test plan

- **`app-core` unit, `RemoveTimeRanges`:** magnetic and non-magnetic main; J/L pair; detached audio;
  speeds 0.5x and 2x, reverse, curve; ranges over clip edges, in gaps, touching, overlapping, unsorted;
  slivers on two tracks that need two passes; links per segment; locked scope, linked and unrelated
  tracks; forced main track; music trimmed at the new end, music that outlasts the video untouched;
  adjacent titles trimmed, not moved to another track; voiceover longer than the main track; empty
  main track; project markers unchanged; everything / nothing removed; redo gives equal projects.
- **Property tests** (random projects and ranges): the result validates; undo restores exactly; scoped
  duration = old - removed; for random kept times `t`, each scoped clip shows at `map(t)` the content
  it showed at `t` (within one frame); two linked clips keep their offset.
- **Captions:** pause inside a word keeps the text; words at both ends and in the middle; Polish
  letters; spans; newline; blank caption dropped; SRT without words; locked track.
- **Pure functions:** `detect_silences` on synthetic envelopes (blip, final burst, coverage gap,
  padding at edges, inward rounding at 29.97 fps); `suggest_threshold`; `word_ranges` across lines.
- **`find_fillers`** tables for both languages. Must match: "yyy", "Eee,", "hmm", "chm", "umm", "ehm",
  "er-um". Must not match as a sound: "hum", "5 mm", "e". Phrases over punctuation do not match.
- **`engine`:** tone-silence-tone gives the expected levels; `speech_blocks` equals the old mix.
- **`src-tauri`:** analysis, cancel, stale after an edit, valid after undo; `keep_fillers` reaches the
  fake recogniser as a prompt for `pl` and `en` only; text to speech with a fake: one undo step, equal
  texts share media, overlap opens a second track, cancel leaves no files. An ignored Windows test
  speaks `Zażółć <b>&"gęślą"</b>` with a real voice.
- **Vitest:** transcript mapping and selection, delete sends the right refs, filler defaults, the
  *keep fillers* default per entry point, silence list, stale state, speech section with no voices.
- **E2E** `22-speech-tools.spec.ts` with `CUTFRAME_TEST_MEDIA`: analyse, remove, undo in one step;
  imported ASS karaoke as a transcript, cut a word; read a title aloud with the fake voice.
- **Manual:** a real Polish talking-head clip: lip sync at the end of a cut hour, no clipped word
  ends, and how many real fillers the app's own models keep with and without the prompt.

## 11. Diagrams

### 11.1 Silence removal

```mermaid
sequenceDiagram
    participant UI as Silences view
    participant IPC as src-tauri
    participant ENG as engine speech
    participant DOC as app-core
    UI->>IPC: startSilenceAnalysis(track)
    IPC-->>UI: JobId
    IPC->>ENG: speech_envelope(speech clips only)
    ENG-->>IPC: envelope, kept in AppState
    IPC-->>UI: silenceAnalysisReport, jobFinished
    loop each slider step
        UI->>IPC: detectSilences(settings)
        IPC->>DOC: detect_silences(envelope)
        IPC-->>UI: ranges
    end
    UI->>IPC: removeSilences(checked ranges, cutMain)
    alt analysis matches the project
        IPC->>DOC: RemoveTimeRanges (one undo step)
        IPC-->>UI: projectChanged
    else the sound changed
        IPC-->>UI: error stale
    end
```

### 11.2 `RemoveTimeRanges`

```mermaid
flowchart TD
    A["ranges, tracks, words"] --> B["scope closed over links, lock check"]
    B --> C["round, merge, absorb slivers"]
    C --> D["map(t)"]
    D --> E["scoped clips: split, drop, shift"]
    D --> F["captions: map times, remove words"]
    D --> G["other clips: shift, trim (main track in scope)"]
    E --> H["normalise, validate once, swap in"]
    F --> H
    G --> H
```

### 11.3 Silences view

```mermaid
stateDiagram-v2
    [*] --> Empty
    Empty --> Analysing: Analyse
    Analysing --> Review: report
    Analysing --> Empty: cancel or error
    Review --> Review: slider or checkbox
    Review --> Stale: sound edited or pauses removed
    Stale --> Analysing: Analyse again
    Stale --> Review: undo
```

## 12. Task breakdown

| # | Agent | Task |
|---|---|---|
| B1 | backend, `app-core` | `TimeRange`, `WordRef`, `cut_scope`, `captions::remove_words`, `RemoveTimeRanges`, labels, tests |
| B2 | backend, `app-core` | `speech_tracks`, `speech_clips`, `detect_silences`, `suggest_threshold`, `word_ranges`, `find_fillers` |
| B3 | backend, engine + shell | `speech_blocks`, `speech_envelope`, the analysis job and state, silence commands, `stale`, threshold tuning |
| B4 | backend, shell + `speech` | `get_speech_tracks`, `cut_words`, `find_filler_words`, `keep_fillers` |
| B5 | backend, `app-core` + shell | `AddSpeech`, the synthesiser trait, Windows, macOS and fake voices, the job and commands |
| F1 | frontend | mode switch, speech scope controls, Transcript view, cutting words |
| F2 | frontend | Silences view and the timeline overlay |
| F3 | frontend | filler list, *Keep filler words* switch |
| F4 | frontend | *Read aloud* section and menu entry |
| T1 | backend + frontend | e2e spec 22, `docs/architecture/` (03, 05, 08), catalog rows F3.09-F3.12, macOS CI run (B5 adds macOS code) |

B1 → B2 → B3 and B4; B5 needs only the label. Each F task follows its B task and the regenerated
`bindings.ts`. No `devops` work: no new dependency and no packaging change.

## Risks

- **Missing fillers.** In real speech whisper may drop fillers, and what is not in the transcript
  cannot be found or cut there (§4.5).
- **Word times** come from whisper and can be off, so a cut word may leave a trace of sound. The user
  can undo or trim. Silence removal does not depend on them.
- **Jumps.** The 5 ms fades prevent clicks, but a talking head jumps in the picture at a cut, and room
  tone changes can be heard. Crossfades at cuts would be a separate feature.
- **Clip count.** An hour with 600 cuts gives about 1 200 clips; combo animations restart on every
  part, as with any split.
- **Noise.** Music under the speech in the same recording hides pauses from energy detection.
- **macOS voices** are only checked in CI; no Mac is available for a listening test.
