# Design: auto highlights and auto edit

- **Status:** Accepted; implemented (task 0970)
- **Date:** 2026-12-29
- **Features:** F4.12 (auto highlights), F4.13 (smart auto-edit). Audited 2026-12-29: neither exists in the code.
- **Builds on:** `auto-enhance-cover.md` §3 (`vision::cover`), `speech-tools.md` §4 (envelope, pauses, transcript),
  `beats.md` (beats, markers), `motion-analysis.md` §5, §7 (cuts, reframe), `timeline-editing.md` §4.8 (paste).
- **No ADR, schema change, dependency, model or download.** The results are ordinary clips.

## 1. Decisions

| Topic | Decision | Rejected (why) |
|---|---|---|
| Highlights input | One video clip on the open timeline | A media item (captions, speed and trims live on the timeline; *add to timeline* is one click); the whole timeline (every sample would need a render, and copies of many clips) |
| Without a transcript | Pauses and pictures decide. Captions, when there are any, improve the edges and the speech score | Requiring or offering a Whisper download |
| Analysis and choice | One slow job per clip, kept in memory; length and count then answer at once | A new analysis per setting |
| Picture sampling | A key frame about every 2 s; every frame only where two samples differ much | Every frame (20 min for an hour of 4K30) |
| Applying highlights | **Copies at the end of the main track**; the recording stays. *Export...* per highlight sets the in/out range | Cutting the recording down (loses it); a project per Short (cannot be one undo step); compounds (hide the clips the user wants to trim) |
| 9:16 | Optional; changes the **project format** and reframes the copies in the same undo step. The apply is a job, so faces are looked for in the chosen ranges only | A separate reframe afterwards (two steps); reframing without the format (no effect) |
| Auto-edit order | Media in the order of the media panel, one moment each, then a second round | One clip after the other (jump cuts); shuffling (not repeatable) |
| Too little footage | The edit ends early and says so | Repeating or slowing footage |
| Clip sound | Silent (volume 0), or quiet (0.2) under the music by choice | Removing the sound (cannot be turned up again) |
| Review | A non-modal left panel tab, *Auto* | Dialogs, as the task says (they hide the native preview and block seeking, `speech-tools.md` Decisions) |

**Non-goals:** audio-only or several clips as highlights input, zooms and transitions in the auto edit, choosing the best
part of the song, anything for MCP (task 1000 works with ordinary clips and ranges, so nothing here is in its way).

## 2. User flow

**Highlights.** Clip menu *Auto highlights...* opens the tab with that clip. *Find highlights* runs the job. Then *Up to* 15 /
30 / 60 s (default 30) and *How many* 1 to 10 (default 5) update the list at once, best first, all checked: picture, time,
length, first words, reasons. A click seeks there; *Play* stops at the end of the fragment. *Vertical 9:16*
(default off) and *Add N highlights*. Then the rows of the added clips get *Export...*: it sets the timeline's in/out range
to the clip and opens the export dialog.

**Auto edit.** Select videos and photos in the media panel, context menu *Auto edit...* (an audio file in the selection
becomes the music). In the tab: the media, *Music* (a select of the project's audio media), *Prepare* (job). Then *Pace*,
*Length* (15 / 30 / 60 s / whole song, default 30 s), *Keep the clips' sound quietly*, and a storyboard of the segments
with their lengths. A click plays that moment in the source preview; its *x* replaces it with the next best one. *Create edit*.

Each apply is one undo step: `addHighlights`, `autoEdit`. No new shortcuts.

## 3. Analysis

### 3.1 Pictures (shared, `src-tauri/src/moments.rs`)

`look_at(ctx, media, range)` for a range of media time:

1. `sampled_frames` at a long side of 640, every `clamp(range / 8, 0.5 s, 2 s)`. `cover::look` with YuNet per picture.
2. `vision::cover::rate(&[CoverLook]) -> Vec<Option<f32>>` is the scoring part of `choose`, moved out: the known weights,
   `None` for black, empty and blurred frames (also relative to the sharp frames of the video). `choose` uses it.
3. `change` is the distance to the sample before: `Look::{new, distance}` of `vision::scenes`, now private, become public as `Glance`.
4. **Cuts:** neighbours with `change > 0.15` may have a cut between them, and so may the ends of the range, before the
   first and after the last sample. Such spans, 0.6 s longer on both sides and merged,
   go through `source_frames` and a `SceneDetector`; cuts outside the span proper are dropped. Two cuts back to the
   same picture within 2 s can be missed.

```rust
// app-core/src/moments.rs (pure; times are media time)
pub struct Sample { pub time: Time, pub rating: Option<f32>, pub face: bool, pub change: f32 }
pub struct Footage { pub range: Range<Time>, pub samples: Vec<Sample>, pub cuts: Vec<Time> }
```

Results are kept for the session by content hash and range, and dropped with the project. A photo, or the first picture of an
animated sticker, is one sample without a rejection: the user picked it.

### 3.2 Sound (highlights only)

`beats::only(project, clip)` through `speech_envelope`: the clip alone, as it plays, without volume and fades, also when its
sound was detached. Under 1 % of
the windows above -50 dBFS, or no audio stream: **no sound**. The auto edit does not listen to the clips, because the music
replaces them.

### 3.3 Job

Highlights: sound 0-15 % of the progress, pictures to 90 %, cuts to 100 %. Auto edit: the music's onsets and
`detect_beats` first, then the media by duration. Cancel is checked per block and frame. At most 60 minutes of source time
in all, as for the reframe. A finished `Footage` stays cached after a cancel.

### 3.4 Cost

**Measured** 2026-12-29 on the owner's PC with a release build (the ignored tests `real_media_timing` and
`a_real_ten_minute_talk`), one below-normal job, YuNet included. *Pictures* are the samples, *cuts* the search between them:

| Source | Samples | Pictures | Cuts | Sound |
|---|---|---|---|---|
| Talking head, 10 min 1080p30 H.264, key frame every second | 301 | 16.9 s (56 ms each) | 34.6 s | 0.7 s |
| The same person, 127 s 1080p VP8, key frame every second | 64 | 2.3 s | 4.9 s | |
| `long-1080p-h264-5min.mp4`, key frame every 8.3 s | 150 | 18.0 s | 0.6 s | |
| `phone-1080p-h264-sdr-30s.mp4`, key frame every 8.3 s | 15 | 2.3 s | 0.5 s | |
| `phone-iphone-4k-...mov` (4K30 HEVC), key frame every 8.3 s | 15 | 11.6 s | 5.4 s | |
| `phone-android-4k60-hevc-30s.mp4`, key frame every 4.2 s | 15 | 14.7 s | 3.1 s | |

- With rare key frames `sampled_frames` decodes on. Scaled from the 30 s file (17 s for pictures and cuts), 10 min of such 4K30
  take about 6 min and an hour about 34 min. 4K footage with a key frame every second was **not measured** (there is no such
  test file); the 0.5 min for 10 min estimated for it before is unconfirmed.
- The search for cuts is the larger part for the talking head, although it finds none. Which spans are decoded, and why
  neighbours there differ by more than 0.15, was not looked into.
- Choosing from the finished analysis takes 2 ms for 10 minutes.

**Found** in the ten minutes (sound off from 2:00 to 3:00, picture blurred from 5:00 to 6:00): 29 of the 30 blurred samples and 1 of
the other 271 have no rating, and at 15, 30 and 60 s there are 5 of 5 fragments, none in the silent or the blurred minute
(one per list ends 0.13 s into the silence). The file
is a loop of 127 s, so the first three of a list are the same moment of three rounds.

## 4. Highlights (`app-core/src/highlights.rs`, pure)

Times count from the clip's start. Samples and cuts are mapped with `offset_of_content`, so speed, curves and reverse work.

**Edges.** `detect_silences` with `suggest_threshold`, at least 300 ms, padding 100 ms. A fragment starts at the end of a
pause (or of the clip's start) and ends at the start of one (or at the clip's end). A scene cut inside the pause moves the
edge to the first frame after the cut (`frame_after_cut`), if the length stays allowed. Further than 2 s from every edge,
each whole second is an edge too, so noise and music without pauses still give fragments. Without sound, cuts take the
place of pauses. Edges are whole frames. The start and end of the clip get no bonus: nothing says that they are good places.

**Transcript:** the caption track with the most timed words over the clip, if they span half of it. An edge is a *sentence
edge* when the word before it ends in `. ? ! …`; without a transcript, when the pause lasts 600 ms.

**Candidates:** every pair of edges between 0.6 and 1 times the asked length. Rejected:

- with sound: pauses are over 40 % of it, or one lasts 4 s;
- over 20 % of its samples have no rating, or its first one, or it has no sample.

| Term, `0..=1` | Weight | From |
|---|---|---|
| speech | 0.35 | `clamp((share outside pauses - 0.6) / 0.4)`; with a transcript the mean of that and `min(words per second / 2.5, 1)` |
| lively | 0.20 | mean level of the windows above the threshold, from the lowest to the highest candidate (0.5 when they differ under 1 dB) |
| picture | 0.25 | mean rating of the samples |
| face | 0.10 | share of samples with a face |
| motion | 0.10 | mean `change`, without the jumps to another scene, from the lowest to the highest candidate (0.5 when they differ under 0.01) |

`score = sum / weights in use` (without sound: the last three), plus per edge 0.05 for a sentence, 0.03 for a pause or cut.
**Choice:** best score first, ties by earlier start, then shorter. First only fragments at least the asked length apart; if
that gives too few, any that do not overlap. Fewer good ones than asked: fewer are returned, never a rejected one.
**Reasons:** the up to two terms with the largest weighted lead over the mean of all candidates.

Checked on `people\talking-1080p-ccbysa.webm` (127 s, street noise): the threshold comes out at -32 dBFS and gives 31 pauses
of 300 ms, one every 4 s. A fixed -35 dB finds none.

```rust
pub struct HighlightSettings { pub max_length: Time /* 10..=180 s */, pub count: u32 /* 1..=10 */ }   // IPC
pub enum HighlightReason { Speech, Lively, Picture, Face, Motion }                                      // IPC
pub struct Highlight {                                                                                  // IPC
    pub range: TimeRange,          // from the clip's start
    pub picture: Time,             // media time of its best sample, for the thumbnail
    pub reasons: Vec<HighlightReason>,
    pub text: Option<String>,      // the first 12 words, from the user's captions
}
pub struct HighlightList { pub highlights: Vec<Highlight>, pub has_sound: bool, pub has_transcript: bool } // IPC
pub fn find_highlights(project: &Project, clip: &Clip, footage: &Footage, envelope: &[f32],
    settings: &HighlightSettings) -> HighlightList;
```

## 5. Applying highlights (`command/highlights.rs`)

```rust
pub struct HighlightCopies { pub paste: PasteClips, pub clips: Vec<ClipId> /* one per range */ }
pub fn copy_highlights(project, clip: ClipId, ranges: &[TimeRange], name: &str) -> Result<HighlightCopies, CommandError>;
```

- The checked ranges, in time order, become one `ClipboardContent` for `PasteClips` at the end of the main track.
  `PasteClips` gets `with_label(HistoryLabel)`; it already makes ids, tracks and undo, and lets later clips follow.
- Per range: the clip as a main-track item, and the parts of its linked sound and of the captions on visible caption tracks.
  Parts are made with `split_clip`, so keyframes, effects, speed and caption words stay right; a caption none of whose words
  are left is dropped. No transition, no group; a **new link per range** for the picture and its sound, made here
  (`PasteClips` maps one old link to one new one). Captions stay unlinked, since a track holds one clip of a link at most;
  they follow the main track anyway. 5 ms audio fades
  (`CUT_FADE` of `remove_ranges.rs`, private now).
- Picture clips are named `"{name} {n}"`; the UI sends the localised `name`, as for `combineClips`.
- Errors: `TrackLocked` (main track), `InvalidValue` (no video clip, no range, one that is empty, outside or overlapping).

**9:16:** the job runs `find_subjects` (made `pub(crate)`) over the media range of each copy (stage `findingSubject`). Then,
on a scratch copy of the project, it applies `SetProjectSettings` (1080 x 1920, rates unchanged; left out when the canvas is
9:16) and the paste, computes `reframe` for each copy, and reverts both. The edit is
`Batch(AddHighlights, [settings, paste, AutoReframe])`; without 9:16 it is the paste alone.

## 6. Auto edit (`app-core/src/auto_edit.rs`, pure)

**Beats.** `b[0..]` in song time. The music starts at `b[0]`, so the edit begins on a beat. Under two beats: a grid of 0.5 s
from 0, and `bpm: None`. A cut every `n` beats, `n` of 1, 2, 4, 8, 16 whose length is nearest (by ratio) to 1 s (*fast*), 2 s
(*medium*) or 4 s (*slow*): 2, 4 and 8 at 120 BPM. The edit ends on the last beat within the asked length.

**No drift:** boundary `j` is `round_to_frame(at + b[j] - b[0])` with `at` the end of the main track: always from the beat
itself, never from the segment before, so it is at most half a frame off. The first segment starts exactly at `at`.

**Moments per media.** With `L` the longest distance of two boundaries `n` beats apart: for each rated sample, a window of
`L` around it, moved so that it lies inside one scene, and dropped if it holds a sample without a rating. By rating, those
that do not overlap (one that overlaps by up to a frame, the rounding of the cuts, moves behind the other); the
windows of excluded samples count as taken, so *another moment* is not the same shot half a second
later. A media without a scene of length `L` offers its longest scene without such samples once, if that lasts
a beat. A photo is one moment of any length; so are animated stickers, which loop.

**Distribution.** Rounds over the media in the given order, each giving its next best moment. When fewer segments are left
than media have moments, the best rated ones get them, in order. A short moment ends on the last beat it reaches and the next
segment starts there. Until the end, or no moments are left. At last the moments of each media are put in time order among its places.

```rust
pub enum AutoEditPace { Fast, Medium, Slow }                                                            // IPC
pub struct MomentRef { pub media: MediaId, pub sample: Time }                                           // IPC
pub struct AutoEditSettings { pub pace: AutoEditPace, pub length: Option<Time> /* None: whole song */,
    pub keep_sound: bool, pub excluded: Vec<MomentRef> }                                                // IPC
pub struct AutoEditSegment { pub moment: MomentRef, pub source_in: Time, pub start: Time /* in the edit */,
    pub duration: Time }                                                                                // IPC
pub enum UnusedReason { Unreadable, NoGoodPicture, TooShort, NoRoom }                                   // IPC
pub struct UnusedMedia { pub media: MediaId, pub reason: UnusedReason }                                 // IPC
pub struct AutoEditPlan { pub segments: Vec<AutoEditSegment>, pub duration: Time, pub bpm: Option<f32>,
    pub ends_early: bool, pub unused: Vec<UnusedMedia> }                                                // IPC
pub struct Material { pub media: MediaId, pub footage: Option<Footage> /* None: unreadable */ }
pub fn plan_auto_edit(project: &Project, material: &[Material], beats: &[Time], music: MediaId,
    settings: &AutoEditSettings) -> AutoEditPlan;
// command/auto_edit.rs
pub fn build_auto_edit(project, plan: &AutoEditPlan, music: MediaId, beats: &[Time], keep_sound: bool)
    -> Result<PasteClips, CommandError>;                                                                // label AutoEdit
```

The segments go to the end of the main track, the music under them on a new audio track, with a 1 s fade-out when the song goes on,
and its beats as beat markers, so snapping and *Cut to the beat* work afterwards. Existing clips stay. Errors:
`TrackLocked`, `MediaNotFound`, `NothingToEdit` (no segments).

## 7. IPC and jobs

```rust
#[tauri::command] pub async fn start_highlight_analysis(state, clip: ClipId) -> Result<JobId, IpcError>;
#[tauri::command] pub fn find_highlights(state, settings: HighlightSettings) -> Result<HighlightList, IpcError>;
#[tauri::command] pub async fn start_adding_highlights(state, request: AddHighlightsRequest) -> Result<JobId, IpcError>;
#[tauri::command] pub async fn start_auto_edit_analysis(state, media: Vec<MediaId>, music: MediaId) -> Result<JobId, IpcError>;
#[tauri::command] pub fn plan_auto_edit(state, settings: AutoEditSettings) -> Result<AutoEditPlan, IpcError>;
#[tauri::command] pub fn create_auto_edit(app, state, settings: AutoEditSettings) -> Result<(), IpcError>;

pub struct AddHighlightsRequest { pub clip: ClipId, pub ranges: Vec<TimeRange>, pub name: String, pub vertical: bool }
#[derive(Event)] pub struct HighlightsAddedReport { pub job_id: JobId, pub clips: Vec<ClipId>,
    pub without_subject: Vec<ClipId> }     // centred; before job-finished
```

- `JobKind::{Highlights, AutoEdit}`, own below-normal lanes, one `JobSlot` each (`busy`; analysing and adding highlights share
  one). New stage `ratingMoments`; the 9:16 part uses `findingSubject`. The analyses need no report: after `job-finished` the UI asks.
- `src-tauri/src/{highlights,auto_edit}.rs` keep the last analysis like `SilenceState`: quit cancels, another project clears.
- `start_adding_highlights` tries the copy out first, so `stale`, `trackLocked` and `invalidEdit` that are known at the start come
  at once. Without `vertical` the job is quiet (not in the job list): it is done in milliseconds.
- `create_auto_edit` plans again under the document lock. The plan is deterministic, so it is the reviewed one.
- **Stale.** Highlights: the clip is gone or its `source` or `duration` changed, or the media's content hash. Moving, styling
  and captioning are fine; undo makes the analysis fit again. Auto edit: a media or the music was removed or its hash
  changed. Checked by the find and plan commands, and again under the lock when applying.
- **Immediate errors:** `busy`; `invalidEdit` (no video clip, a loop, freeze or compound; settings out of range; a time beyond
  ±2^53; no or over 200 media, music that is no audio media); `unavailable` (the clip or the music is offline, over 60
  minutes). **Results:** `cancelled`, `stale`, `trackLocked`, `unavailable` / `io`, `internal`. Media of an auto edit that is
  offline or unreadable is `unused`, not an error.

## 8. UI

`LeftTab` gets `"auto"`, with a switch *Highlights | Auto edit* like the captions modes. `features/auto/`: `AutoPanel.tsx`,
`HighlightsView.tsx`, `AutoEditView.tsx`, `highlightStore.ts`, `autoEditStore.ts`, `autoSync.ts` (events), built like
`silenceStore`: coalesced queries, asked again on every project change. Pictures are filmstrip tiles (`tileBackground`,
`skimFrame`), photos their thumbnails. Play pauses on the first tick at or after the end. Source preview through
`previewMedia` and `seekSource`; a seek on the timeline goes back with `previewTimeline`.

**States:** nothing chosen, running (`InlineJobProgress`), result, empty, stale (greyed list, *Analyse again*), added.
Failures are toasts.

| Key | English | Polish |
|---|---|---|
| tab, history `autoEdit` | Auto / Auto Edit | Auto / Automatyczny montaż |
| history `addHighlights` | Add Highlights | Dodanie najlepszych fragmentów |
| modes | Highlights / Auto edit | Najlepsze fragmenty / Automatyczny montaż |
| clip menu, media menu | Auto highlights... / Auto edit... | Najlepsze fragmenty... / Automatyczny montaż... |
| intro highlights | Finds the best parts of a long recording. Select a video clip on the timeline. | Znajduje najlepsze części długiego nagrania. Zaznacz klip wideo na osi czasu. |
| find, again | Find highlights / Analyse again | Znajdź fragmenty / Przeanalizuj ponownie |
| stage, job names | Looking for the best moments | Szukanie najlepszych momentów |
| settings | Up to / How many / Vertical 9:16 | Do / Ile / Pion 9:16 |
| vertical hint | Changes the format of the whole project. Undo brings it back. | Zmienia format całego projektu. Cofnięcie go przywraca. |
| reasons | Speech / Lively / Good picture / Face / Movement | Mowa / Żywy dźwięk / Dobry obraz / Twarz / Ruch |
| row | Play / Export... | Odtwórz / Eksportuj... |
| add (plural forms) | Add {n} highlights | Dodaj fragmenty ({n}) |
| clip name | Highlight | Fragment |
| hint, no transcript | With captions, fragments end with whole sentences. | Z napisami fragmenty kończą się na pełnych zdaniach. |
| empty highlights | No good fragment of this length. Try a shorter one. | Brak dobrego fragmentu tej długości. Wybierz krótszą. |
| stale | The clip or media changed since the analysis. | Klip lub multimedia zmieniły się od czasu analizy. |
| added, centred | Added to the end of the timeline. / No face found in {n}: centred. | Dodano na końcu osi czasu. / Bez twarzy ({n}): wyśrodkowano. |
| intro auto edit | Cuts your clips to music. Select videos and photos in Media, then Auto edit... | Montuje klipy do muzyki. Zaznacz filmy i zdjęcia w Multimediach, potem Automatyczny montaż... |
| fields | Music / Pace / Length / Whole song | Muzyka / Tempo cięć / Długość / Cały utwór |
| no music | Import a song first. | Najpierw zaimportuj utwór. |
| pace | Fast / Medium / Slow | Szybkie / Średnie / Wolne |
| sound | Keep the clips' sound quietly | Zostaw cicho dźwięk klipów |
| buttons | Prepare / Create edit / Use another moment | Przygotuj / Utwórz montaż / Użyj innego momentu |
| no beat | No steady beat found: cuts at even distances. | Nie znaleziono stałego rytmu: cięcia w równych odstępach. |
| ends early | Not enough footage: the edit ends after {time}. | Za mało materiału: montaż kończy się po {time}. |
| unused | Cannot be read / No sharp picture / Too short / No room left | Nie można odczytać / Brak ostrego obrazu / Za krótki / Zabrakło miejsca |
| empty auto edit | None of the clips can be used. | Żadnego klipu nie da się użyć. |

## 9. Tests

| Done when | Test |
|---|---|
| 10-min talking head: 3 or more candidates, none silent or blurred | `app-core`: a made-up 10-min envelope and samples with silent and blurred stretches; property: no result breaks a rejection rule, overlaps or is too long, and the same input gives the same list. `src-tauri`, ignored without `CUTFRAME_TEST_MEDIA`: `people\talking-1080p-ccbysa.webm` looped to 10 min (stream copy) with a silent and a blurred minute put in; log the time |
| Applying is one undo step | `app-core`: copies with linked sound, captions, speed, reverse, a locked and a non-magnetic main track, 9:16 with a fake subject; undo restores the project exactly, redo gives the same ids |
| Cuts within one frame of 120 BPM | `app-core` property: any tempo, frame rate and `at` off the grid: every cut within half a frame of its beat, also the last of 10 minutes. `src-tauri`: the 120 BPM WAV of the beat tests through the job |
| Trimmed at scene cuts | `app-core` property: no segment contains a cut. `src-tauri`: `scene-cuts.mp4` through the job |
| Both flows | E2E `38-auto-highlights-edit`: `face-pan-2s.mkv` looped to 60 s with tone bursts, a silent and a black stretch made by FFmpeg at run time: highlights avoid both, add two with 9:16, one undo; `scene-cuts.mp4` and a photo to the 120 BPM drums: cuts within a frame, one undo |
| UI logic | Vitest: both views in every state, unchecking, excluding, stale, *Export...* range, play stops at the end |

`vision`: `choose` unchanged by `rate`; `Glance`. Job tests: cancel, `busy`, stale before and during applying, offline media,
another project. **No new goldens:** nothing is drawn in a new way; the existing ones cover reframed clips and cuts.

**What this cannot prove:** that the fragments are *interesting*. The synthetic media has no speech or faces, and the one real
talking head lasts two minutes, so its loop repeats itself. Real songs, phone key frames and an hour of 4K are open manual checks.

## 10. Limits

- A joke or a point that needs context is not understood; long pauses for effect count as silence.
- A recording already cut into many clips is analysed one clip at a time: find highlights before removing pauses.
- Music or overlays that run past the end of the main track lie over the added clips.
- Captions styled for 16:9 can be too wide in 9:16.

## 11. Tasks

| Step | Agent | Content |
|---|---|---|
| B1 | backend | `cover::rate`, `Glance`, `moments.rs` in `app-core` and `src-tauri`, tests |
| B2 | backend | `highlights.rs`, `copy_highlights`, `PasteClips::with_label`, both jobs, IPC, bindings |
| B3 | backend | `auto_edit.rs`, `build_auto_edit`, job, IPC, bindings |
| F1 | frontend | tab, highlights view, menu entry, strings, first half of e2e 38 |
| F2 | frontend | auto edit view, media menu entry, strings, second half |

With the code: `docs/architecture/` 03, 05, 06, 08, `docs/testing-e2e.md`, and the status of F4.12 and F4.13.
