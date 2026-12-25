# Design: beat detection and cutting to the beat

- **Status:** Implemented (task 0740). A record, not a spec.
- **Date:** 2026-12-24
- **Features:** F3.20 automatic beat detection, F3.21 auto-cut to the beat. Audited 2026-12-24, before
  the work: only the manual beat markers of F2.85 existed (**B**, `audio-basics.md` §6.6).
- **Builds on:** `audio-basics.md` §6.6 (beat markers, snapping), `timeline-editing.md` §3.7 (following),
  §4.3 (trim), §4.4 (split), `speech-tools.md` §4.2 (the 16 kHz mix), `performance.md` §3 (jobs).
- **No ADR and no schema change:** a beat is a clip marker in the beat colour, as before. One direct
  dependency of `engine`, `rustfft` (MIT OR Apache-2.0), which was in the tree already through `tract`.

## 1. Decisions

| Topic | Decision | Rejected (why) |
|---|---|---|
| What a beat is | A clip marker in `BEAT_MARKER_COLOR`, the same for detected and tapped ones | A marker kind or a beat list on the clip (schema change; two kinds of beats to snap and cut to) |
| What is analysed | The clip alone, as it plays (trims, speed), without volume, fades and effects | The source file (every beat would have to be mapped through speed curves and reverse) |
| Finding beats | Spectral flux + autocorrelation + dynamic programming (Ellis 2007), our own code | A model or a C library (download, GPL licences of the usual ones; the classic method is enough for music with a beat) |
| Detecting again | Replaces all beat markers of the clip, also tapped ones; one undo brings them back | Merging (doubled beats a few ms apart) |
| Cutting | Two ways: *shorten* the clips to end on beats, or *split* them at the beats | Only splitting (a montage of whole clips would not change); choosing the "best" part of a clip |
| Which clips | The main track, from the first beat to the last | The selection (the music clip is selected, that is where the controls are) |
| The music | Never moves when clips are shortened | Following the main track (the beats would move away from the cuts made for them) |

## 2. User flow

Inspector section **Beats**, for one selected clip with sound; *Beats...* in the clip menu reveals it.

1. *Detect beats* runs a job (progress, *Cancel*). The toast says how many beats and about which tempo,
   or that there is no steady beat (then **B** still works). The bin button removes the markers.
2. *Cut to the beat* shows as soon as the clip's track has beat markers: *Shorten clips* / *Split
   clips*, *Cut on* every 1, 2, 4, 8 or 16 beats (default 4), *Count from* beat 1..n. The toast counts
   the cuts, and the clips that were too short to reach a beat.

Each of the three edits is one undo step: `detectBeats`, `clearBeats`, `cutToBeat`. Fast pieces (above
about 165 BPM) usually get every second beat; *every 2 beats* of the real tempo is then *every beat*.
Slow pieces with eighth-note hats can get two markers a beat (82 BPM read as 164); choose twice the step.

## 3. Model (`app-core`)

```rust
// beats.rs
pub const BEAT_MARKER_COLOR: Rgba8;                         // #22d3ee, as in ui beatMarker.ts
pub fn detect_beats(onsets: &[f32]) -> Vec<Time>;           // pure, §4.2
pub fn beat_times(track: &Track) -> Vec<Time>;              // timeline times, sorted, each once
pub struct BeatChoice { pub track: TrackId, pub every: u32, pub offset: u32 }     // IPC

// command/beats.rs
SetBeatMarkers::new(clip, times: &[Time])                   // other markers stay
pub enum BeatCutMode { Shorten, Split }                     // IPC
pub struct BeatCutReport { pub cuts: u32, pub too_short: u32 }                    // IPC
pub fn cut_to_beats(project, choice, mode) -> Result<(Box<dyn Command>, BeatCutReport), CommandError>;
```

## 4. Detection

### 4.1 Onsets (`engine::beats`)

`onset_strength` feeds `speech_blocks` (16 kHz mono, any length, constant memory) through a 512-sample
Hann window every 10 ms. The magnitudes of 24 bands from 40 Hz to 7.5 kHz are compressed with
`ln(1 + 100 x)`; the value is the sum of their rises since the window before, those below 160 Hz
counted twice.

### 4.2 Beats (`app_core::beats`)

1. Subtract the mean of ±0.5 s, clip at 0, divide by the deviation.
2. **Tempo:** the autocorrelation at lags of 55..210 BPM, plus its values at twice the lag and at the
   bar (weights 2, 1 and 3), weighted by a log-Gaussian around 120 BPM (1 octave). The bar repeats
   best; it is the best of three, four and six beats. Accents three sixteenths apart can repeat
   better than the beat but make no such bar. Below 12 % periodicity there is no beat. The exact
   period is read off the peak at four times the lag.
3. **Beats:** an even grid (spacing and offset with the most onset strength, fitted from the middle
   outwards). Dynamic programming over the onsets with a cost of `100 ln²(distance / period)` runs too
   and wins when the grid hits less than 70 % of its onsets: live music drifts.
4. Weak beats at both ends go; each beat moves to the onset peak within 30 ms.

**Measured** on made-up pop patterns (75, 120 and 150 BPM, ten phases each, about 2 200 beats): every
beat found, 1.9 ms early on average, at most 5.5 ms off. In the app on Windows: under 0.5 s a song.

**Measured on music (2026-12-25):** four real songs in the app gave a wrong tempo twice (82 read as
109, 120 as 80: the tracker followed syncopated accents), so the bar weight and the grid were added. A
bar of four alone lost the beat of a piece in 3/4 (Satie's first Gymnopedie), hence the bars of three.
All four now read right (82, 120, 150 and 77 BPM; 120 wins over 80 by only 4 %). On 39 pieces with
known beats (31 MIDI pieces of OpenMSX, 8 songs of Frets on Fire, from Ubuntu's packages) the tempo is
now off by a third in 2 instead of 8; 7 get every second beat (150 BPM and up).

Known limits: one tempo per clip (a slow drift is followed, a change of tempo is not; split the clip
there), rubato, bars of five or seven beats, and music that stresses the off-beat: its markers
can lie half a beat late throughout.

## 5. Cutting

Beats are the markers of the whole track (a song in several pieces counts through), rounded to the
nearest frame, so a cut is at most half a frame off its marker. The *chosen* beats are every `every`-th
one from `offset`.

- **Split:** one `Batch` of `SplitClips` at the chosen beats inside each main clip, last beat first, so
  the left half keeps the id. Linked sound splits along. A half under one frame is not made.
  1 200 cuts (10 minutes, every beat at 120 BPM) take 0.6 s in a test build (`opt-level` 1).
- **Shorten:** main clips from left to right; each ends on the next chosen beat after its (new) start,
  but never less than half a step after it, so no clip flashes by. A clip too short for that ends on
  its last beat of any kind; without one it keeps its length and is counted. Clips are only ever
  shortened, never lengthened, so no footage appears that was trimmed away. Clips before the first and
  after the last beat stay.
  The ends go as in `TrimClip` (linked clips with the same end go along), the track closes up (gaps on
  a non-magnetic track stay as long as they were), and `follow_main` moves the other clips, except
  everything on the music's track.
- **Refused:** *shorten* when the music is on the main track or linked to it. The UI offers only
  *split* there.

## 6. IPC and job

```rust
#[tauri::command] pub fn start_beat_detection(state, clip: ClipId) -> Result<JobId, IpcError>;
#[tauri::command] pub fn clear_beats(app, state, clip: ClipId) -> Result<(), IpcError>;
#[tauri::command] pub fn cut_to_beats(app, state, choice: BeatChoice, mode: BeatCutMode)
    -> Result<BeatCutReport, IpcError>;
#[derive(Event)] pub struct BeatDetectionReport { pub job_id: JobId, pub clip: ClipId, pub beats: u32,
    pub bpm: Option<f32> }                                  // success, before job-finished
```

`JobKind::BeatDetection` runs on its own below-normal thread, one at a time (`busy`); stage
`detectingBeats`. The job writes the markers itself, once no gesture is open. A clip that was trimmed,
retimed or deleted meanwhile gives `stale`; moving it is fine. Quit cancels.

## 7. UI

`features/beats/beatStore.ts` (job, settings for the session, toasts, tempo of a clip's markers),
`beatSync.ts` (events), `inspector/BeatsSection.tsx`, menu entry `beats`. The timeline leaves out marker
ticks of one colour that would touch, so the beats of a song do not become a solid band.

## 8. Tests

`app-core`: tracker on synthetic onsets (tempos, off-beats, missing beats, drift, noise, speech-like
hits), commands, a property test (every reported cut is within half a frame of a beat, undo restores).
`engine`: onset position, block sizes, 120 BPM within one frame of 60 fps. `src-tauri`: a WAV with 120
BPM through the job to the markers, no beat, stale, refusals. Vitest: the section. E2E: `24-beats`.
**Manual, open:** real music (pop, electronic, rock), a real montage, 1 h of music for the time it takes.
