# Design: audio polish: master true-peak limiter, loudness meter and measurement, per-clip channel mode, recording over a paused timeline, long-take drift correction

- **Status:** Proposed (task 0611). After implementation this file is a record, not a spec.
- **Date:** 2026-12-21
- **Features:** F2.82 (meters: + loudness and limiter reduction), F2.83 (mono/stereo: + per-clip
  channel mode), F2.78 (voiceover: + record without playback, + drift correction); new catalog rows
  for the master limiter and the loudness measurement (orchestrator).
- **Builds on:** `audio-basics.md` (task 0610, implemented: §3 model, §5.1 mixer, §5.2 level ring,
  §5.5 recorder; its "Answers" section records the user's 2026-12-21 answers),
  `playback.md` (§5 clock, §6 audio path), `export.md` §4.5, `clip-speed-audio.md` §5.3,
  `preferences.md`, ADR-0002 (schema), ADR-0003 (IPC), ADR-0004 (threading), ADR-0006 (gestures).
- **ADR:** none. No `CLAUDE.md` rule changes: the output callback is untouched; the limiter runs
  where the mixer already runs (feeder thread, export thread), allocation-free per block; preview
  and export keep one shared path (it grows from `mix_block` to `MasterBus::render`); time stays
  integer flicks; the one new dependency (`ebur128`, MIT, pure Rust) is a leaf measurement library
  behind `engine::audio::loudness`, replaceable without touching a caller; FFmpeg stays the LGPL
  build (`swresample` is already linked).

## Answers recorded (user, 2026-12-21)

| Open question (`audio-basics.md`) | Answer | Where |
|---|---|---|
| 1. **B** and one undo step per tap | Keep as built | nothing to do |
| 2. Folder for generated audio | Keep as built (next to the project, else `Music\Cutframe`) | nothing to do |
| 3. One-channel mic footage | Yes: assume it | per-clip channel mode (§3, §5.3) |
| 4. Limiter / loudness | Both, "as well as possible": true-peak limiter at −1 dBTP, LUFS meter, whole-timeline measurement against −14 LUFS | §5.1, §5.2 |
| 5. Long voiceovers | Yes: assume 30+ minute takes | drift correction (§5.5) |
| 6. Record without playback | Yes | §5.4 |

## Decisions

| Topic | Decision | Rejected (why) |
|---|---|---|
| Limiter: where | A new **master stage** `engine::audio::master::MasterBus` that wraps `mix_block`: mix → master volume → limiter → final clamp. The feeder, scrub grains and every export call it; `mix_block` keeps summing and metering tracks but no longer clamps | Inside `mix_block` (it is stateless per block; a limiter needs state and look-ahead across blocks); in the output callback (rule 4: the callback copies blocks, it does no DSP; and export would not hear it); FFmpeg `alimiter` in a filter graph (sample-peak only, not true-peak; an `AVFrame` per block allocates on the feeder; two code paths for preview and export) |
| Limiter: look-ahead and A/V sync | **Read ahead, do not delay.** The bus keeps an *input cursor* `latency` samples ahead of its *output cursor*: the block it returns for `[s, s+n)` is the limited audio **of `[s, s+n)`**, computed from the mix of `[s+latency, s+latency+n)` pushed into its delay line. At the start of every run (play, seek, loop wrap, return to 1x) it **primes** itself by mixing `[s, s+latency)` once. So the limiter adds **zero** offset to block times: the clock, `AudioBlock.time`, the level ring and the export's `pts` are unchanged, and A/V sync needs no compensation anywhere | Delaying the output by `latency` and shifting the clock (`ClockSample.time − latency`) and the export (`pts`, trimming `latency` samples at the start and padding at the end): four places to keep consistent, an off-by-one risk in each, and the first `latency` samples of every play run would be silence |
| Limiter: run boundaries | The bus detects a discontinuity itself: a call is contiguous iff `start == run_start + sample_offset(out_index)` (exact: flicks divide every common rate's sample period); otherwise it resets its state and primes. Loop wraps and seeks are therefore new runs with fresh limiter state (a hard cut in the mix already) | Callers telling the bus about runs (the feeder has five places that start runs; one forgotten call would mis-align audio by `latency`) |
| Limiter: true-peak detection | **8× oversampled** detection (polyphase, 8 phases × 16 taps, Kaiser-windowed sinc, linear phase) on both channels, **linked stereo** gain (one gain for both channels). Each intersample peak between input samples `m` and `m+1` constrains the gain of both. The detection threshold is the ceiling minus a **0.15 dB guard** (−1.15 dBTP): the worst under-read of 8× detection for content up to 20 kHz at 44.1 kHz is 0.14 dB, so the output's real true peak stays ≤ −1 dBTP. BS.1770-4 Annex 2 asks a *meter* for ≥ 4×; a limiter that must never exceed its ceiling needs the finer grid | 4× with the Annex 2 48-tap filter (under-reads up to ≈ 0.5 dB near 20 kHz: overs of up to 0.5 dB above the ceiling); sample-peak detection (intersample overs of up to +3 dB after the AAC encoder's reconstruction); unlinked channels (gain differences shift the stereo image) |
| Limiter: gain computer | Per input sample `r = min(1, threshold / peak)`; **min-hold** over the look-ahead window `L`; a **release follower** in the dB domain (instant down, exponential up, τ = 150 ms); then **two cascaded moving averages** of lengths `L/2` and `L/2` (an S-shaped attack that reaches the needed gain exactly at the peak, no overshoot, no zipper noise); the audio is delayed by `L + D` (`D` = the detector's FIR delay, 8 samples). Because every value averaged at the peak's position is ≤ the gain the peak needs, the ceiling holds by construction (proof sketch in §5.1) | Exponential attack (never quite reaches the target: overs); a hard gain step at the peak (distortion); program-dependent dual release (more constants to tune for no audible gain at the ≤ 3 dB of reduction a hobby mix sees; the single constant is a documented tuning point) |
| Limiter: constants | Ceiling **−1.0 dBTP** (fixed, YouTube's and EBU R128's recommendation for lossy delivery: AAC reconstruction adds intersample overs), look-ahead `L = 5 ms` rounded to an even sample count (240 at 48 kHz), release τ = 150 ms. Total latency 5.2 ms at 48 kHz: invisible to the user (read ahead, see above) | A user-set ceiling or release (pro mastering controls; YAGNI); 1.5 ms look-ahead (a shorter attack ramp distorts bass) |
| Limiter: on/off | **Project setting** `Project.master_limiter: bool`, default **on** for new projects **and** for migrated ones, toggled in the master volume popover with an undoable `SetMasterLimiter`. The look-ahead path runs whether it is on or off (gain 1 when off), so toggling during playback never shifts the audio in time. Off = today's hard clamp | A preference (a project opened on another PC would export differently: preview/export parity is per project); off for migrated projects (it only changes audio that would hard-clip or that peaks above −1 dBTP, both of which the user never wants; "best possible" is the brief) |
| Loudness measurement: library | The **`ebur128`** crate (0.1.11, MIT, pure Rust port of libebur128): K-weighting, momentary / short-term / integrated with EBU R128 gating, loudness range (EBU Tech 3342), 4× true peak, in `HISTOGRAM` mode (fixed memory, no growing history). Wrapped by `engine::audio::loudness` so it can be swapped | Our own BS.1770 implementation (≈ 300 lines of K-weighting, gating and LRA that a maintained crate already validates against the EBU test sets; we keep our own true-peak code only where the limiter needs a stricter grid); FFmpeg's `ebur128` filter (results come out as frame metadata strings or log lines; an `AVFrame` per block; a filter graph in the feeder) |
| Loudness meter: what and when | Live, during 1× playback: **momentary** (400 ms), **short-term** (3 s), **integrated since playback started** (gated), and **true peak** of the output (after the limiter), measured on the feeder from the bus output, sampled every 100 ms of audio into the existing level ring and therefore shown in step with what is heard. The integrated value resets on each play start or seek, stays across loop wraps, and stays on screen (dimmed) after stop | Measuring before the limiter (the meter would not show what is exported); per-block LUFS values (meaningless below 400 ms); integrated across play runs (mixes unrelated passages) |
| Whole-timeline loudness | (1) **Every export with sound** measures its own audio (the export already runs every sample through the bus) and reports it in `ExportOutcome::Done.loudness`; (2) a **Measure loudness** action (job) renders the timeline's audio through a fresh bus at the project rate without encoding and reports integrated loudness, loudness range, maximum true peak, maximum momentary and short-term loudness. Both compare against **YouTube's −14 LUFS** | Only after export (the user wants to check before a 10-minute render); a live "integrated over the whole timeline" (only true after playing everything once) |
| Automatic normalisation | **No automatic normalisation at export.** Instead the measurement offers **Set master to −14 LUFS**: one undoable `setMasterVolume` with the value Rust suggests (`master × 10^((−14 − I)/20)`, clamped to `0..=4`), shown only when the timeline is more than 1 LU away from −14. Reasons: (a) YouTube already turns louder uploads **down** to −14 and never turns quieter ones up, so only "too quiet" needs action, and the user should hear that change in the preview; a hidden export-time gain would break preview/export parity; (b) normalising at export needs a second full pass (doubles audio time) and still interacts with the limiter; (c) a quiet video may be intentional. After the change the measurement is marked stale ("Measure again"): raising the master drives the limiter harder, so the result lands at or slightly under −14 | Export-time two-pass normalisation (parity, time); an iterative "measure until within 0.1 LU" job (3× the render time for a 0.2 LU gain nobody hears); a normalisation preference (one more hidden switch) |
| Channel mode | `AudioProps.channels: ChannelMode` = `stereo` (default) / `left` / `right` / `mono` / `swap`, a clip audio property set through `setClipProperty`, applied to the voice's stereo PCM **before** volume, fade and pan. `left` / `right` copy that channel to both sides at unity; `mono` is `(L + R) / 2` on both (unity for correlated sources, never clips); `swap` exchanges them. Multichannel sources are downmixed to stereo by the reader first, so the modes act on that stereo pair. Mono sources are already duplicated: every mode sounds the same there and the inspector hides the control | `mono` as `(L + R)/√2` (+3 dB on a centred source: clips a loud dialogue clip); a per-track mode (the problem is one camera file, not a track); per-media (the same file can be used twice in different ways; clip props already travel with detach audio, attribute paste and reset) |
| Recording without playback | `startRecording(timelineSound, playTimeline)`. With `playTimeline: false` the transport stays paused (paused first if playing), nothing plays, and the take lands at the playhead with `source_in = 0` (file sample 0 is the moment recording started; the latency correction is not used: there was nothing to be late against). The choice is remembered in preferences (`recordingPlayTimeline`, v5) | Two commands (one recorder flow with a flag is simpler); always trimming the leading silence (destructive guess; the user trims) |
| Drift: what is measured | Both clocks against the same monotonic clock (QPC on Windows): the **input** by a least-squares line through (file sample index, capture time) of every chunk; the **output** by a least-squares line through (audible timeline time, monotonic time) of the clock readings the recorder already polls every ≤ 5 ms. Their slopes give `ρ` = input samples per second of timeline / nominal rate. Over 30 minutes the fit's slope error is ≈ 0.5 ppm (≈ 1 ms of timestamp jitter over 1,800 s), well under the 20–100 ppm drift of real devices. Online fits (Welford updates, O(1) memory, numerically stable) | The first reading only (today: no drift information); cross-correlating with the mix (a voiceover is not in the mix); trusting nominal rates (USB mics drift by up to 100 ppm: 180 ms per 30 minutes) |
| Drift: how it is corrected | **After the take**, in the stop job: if the predicted drift at the end of the take is ≥ 1 ms, the WAV is **resampled once** by the constant ratio `ρ` with FFmpeg `swresample` soft compensation (`swr_set_compensation` over the whole take, `force_resampling`, 32-tap filter, 1024 phases with linear interpolation: ratio resolution ≈ 0.02 ppm), written next to the take and renamed over it. The take is then placed by the fitted intercepts (more accurate than the first reading). A take with fewer than 10 s of readings, or an implausible ratio (`|ρ − 1| > 0.5 %`), is not resampled (logged) | **Clip speed** (`speed = 1/ρ`: shows "1.00004×" in the inspector, the next speed edit destroys it, preview resamples it live on every play, and `Speed` may not represent ppm ratios); **real-time adaptive resampling while recording** (needs a filtered ratio estimate that is noisy at the start, so the first minutes are slightly wrong; hard to test deterministically; the offline fit uses the whole take); placing only (a start offset cannot fix a gradual drift); a new resampler crate such as `rubato` (MIT, good, but `swresample` is already linked and has the compensation API built for exactly this) |

## 1. Goal and non-goals

Afterwards the mix never clips: a master limiter holds the output at or below −1 dBTP in the
preview and in every export, transparently and with no change in A/V sync. While playing, the
master strip shows the limiter's gain reduction and a loudness readout (momentary, short-term,
integrated since play, true peak). The user can measure the whole timeline's loudness at any time
and sees it after every export, compared with YouTube's −14 LUFS, with a one-click master change
when the video is too quiet. A clip from a camera with the microphone on one channel plays on both
sides ("Left only"). A voiceover can be recorded at the playhead without playing the timeline, and
a 30-minute take stays in sync from start to end.

**Non-goals:** automatic loudness normalisation at export (Decisions), a user-set ceiling, release
or look-ahead, a compressor, multiband anything, LUFS per track, loudness-range control, dither,
per-channel waveforms in the timeline (the waveform keeps showing the media's own mix whatever the
clip's channel mode), real-time drift correction during the take, drift correction of takes
recorded without playback (nothing to drift against), the MCP tools for the new commands (tasks
0990+).

## 2. User flow

| Action | Input | Result | History |
|---|---|---|---|
| Limiter on/off | Master strip → **Master** popover → switch **Limiter (−1 dBTP)**, on by default | `setMasterLimiter(enabled)` | one entry |
| See limiting | While playing: a thin orange bar hanging from the top of the master meter = gain reduction (0 to −12 dB scale); tooltip "Limiter: −2.1 dB" | `audio-levels.reduction` | none |
| Loudness readout | Timeline toolbar, right end, next to the master strip: a compact button **"−15.2 LUFS"** (short-term while playing; integrated of the last play after stop, dimmed; "— LUFS" before any audio) | `audio-levels.loudness` | none |
| Loudness panel | Click the readout → popover: Momentary, Short-term, Integrated (since play), True peak (max since play, red above −1 dBTP); section **Whole timeline**: **Measure loudness** button, then Integrated, Loudness range, True peak max, the verdict against −14 LUFS and, when more than 1 LU away, **Set master to −14 LUFS** | `measureLoudness` job → `loudness-report` | none / `setMasterVolume` (one entry) |
| After export | Export finished view: line "Loudness: −13.8 LUFS · true peak −1.0 dBTP" + verdict | `ExportOutcome::Done.loudness` | none |
| Channel mode | Inspector → Audio: **Channels** select: Stereo / Left only / Right only / Mono (mix both) / Swap left and right. Hidden when every selected clip's source has one channel; "—" for mixed selections | `setClipProperty({ property: "channels" })` on every selected clip with sound | one entry |
| Record over a paused timeline | Voiceover panel: switch **Play the timeline while recording** (on by default, remembered). Off: Record → countdown → recording starts, the preview stays still, elapsed time runs; Stop lands the take at the playhead on a new track | `startRecording(timelineSound, false)` | one entry per kept take |
| Long take | Nothing to do: on Stop the jobs toast shows "Aligning the voiceover…" with progress for long takes, then the take appears | stop job | one entry |

Rules:

- **Play timeline sound** is disabled (and ignored) while **Play the timeline while recording** is off.
- The verdict texts: within ±1 LU → "On target for YouTube"; louder → "YouTube will turn it down
  by {x} dB" (no button needed, but offered); quieter → "{x} dB quieter than YouTube's target".
  Silence (no gated block) → "Too quiet to measure".
- The measurement result is marked **stale** (dimmed, "Measure again") when the project revision
  changes after it was taken.
- Suggested master above +6 dB of change gets a warning line: "The limiter will work hard; listen
  for pumping."

## 3. Model changes (`app-core`)

### 3.1 Types

```rust
// crates/app-core/src/props.rs
/// Which channels of a voice's stereo PCM play (design `audio-polish.md` §3, F2.83). Applied
/// before volume, fade and pan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum ChannelMode {
    #[default]
    Stereo,
    /// The left channel on both sides.
    Left,
    /// The right channel on both sides.
    Right,
    /// `(L + R) / 2` on both sides.
    Mono,
    /// Left and right exchanged.
    Swap,
}

impl ChannelMode {
    /// Maps one stereo frame. `Stereo` is the identity.
    pub fn map(self, l: f32, r: f32) -> (f32, f32);
}

pub struct AudioProps {
    // ... volume, fade_in, fade_out, preserve_pitch, pan
    /// NEW (schema v17). Not animatable. Absent in older files (= stereo).
    #[serde(default)]                            // written always
    pub channels: ChannelMode,
}

// crates/app-core/src/model.rs
pub struct Project {
    // ... master_volume
    /// NEW (schema v17). The master true-peak limiter (−1 dBTP) after the master volume. Absent
    /// in older files: the migration writes `true`; the serde default is `true` too.
    #[serde(default = "yes")]                    // written always
    pub master_limiter: bool,
}
```

`ChannelMode::map` lives in `app-core` so the mixer and tests share it. `AudioProps::default()`
has `channels: Stereo`; `ResetClipProperties` resets it (key `channels`); `DetachAudio` and
attribute copy/paste carry it with the rest of `AudioProps`.

### 3.2 Invariants

None new: both are enums/bools that serde validates. `validate.rs` is unchanged.

### 3.3 `PropertyValue` / `PropertyKey`

```rust
pub enum PropertyValue { /* ... */ Channels(ChannelMode) }   // not animatable: `at` ignored
pub enum PropertyKey   { /* ... */ Channels }
```

`SetClipProperty` applies `Channels` to every listed clip with `audio` (clips without are
skipped, as for `Pan`); `changes()` is false when every clip already has the value. Not a
gesture in practice (a select), but the gesture path works as for every property.

### 3.4 Commands (one history entry each)

| Command | File | Behaviour | Label |
|---|---|---|---|
| `SetMasterLimiter { enabled }` | `tracks.rs` (next to `SetMasterVolume`) | Sets `Project.master_limiter`. `changes()` false when equal (no entry). Never fails | `setMasterLimiter` (new `HistoryLabel`, English "Limiter on/off" → "Toggle limiter", Polish "Przełącz limiter") |

No command for recording mode, loudness or drift: they are not model data. "Set master to
−14 LUFS" is the existing `SetMasterVolume` (phase `commit` directly, ADR-0006 single-shot).

## 4. IPC changes (`src-tauri`)

### 4.1 Commands

New:

```rust
/// Turns the master limiter on or off (audio-polish.md §3.4). One history entry; no entry when
/// unchanged. Errors: none in practice (`internal` on a poisoned state).
#[tauri::command] #[specta::specta]
pub fn set_master_limiter(app: AppHandle, state: State<'_, AppState>, enabled: bool)
    -> Result<(), IpcError>;

/// Measures the loudness of the whole timeline (audio-polish.md §5.2.3): mixes it through the
/// master stage at the project sample rate, no encoding. Progress (`measuringLoudness`) is samples
/// done / samples. On success `loudness-report` comes just before `job-finished` `Ok`. Starting it
/// again while one runs cancels the running one. Errors (before the job starts): none; an empty
/// timeline reports a measurement with every value `None`.
#[tauri::command] #[specta::specta]
pub fn measure_loudness(state: State<'_, AppState>) -> Result<JobId, IpcError>;
```

Changed:

```rust
/// Starts a take (audio-basics.md §4, audio-polish.md §5.4). NEW parameter `play_timeline`:
/// true = today's behaviour (pause if playing, play from the playhead, loop off for the run,
/// `timeline_sound: false` mutes it); false = the transport is paused (paused first if playing)
/// and stays paused; `timeline_sound` is ignored. Errors unchanged.
pub fn start_recording(app: AppHandle, state: State<'_, AppState>, timeline_sound: bool,
    play_timeline: bool) -> Result<(), IpcError>;
```

- `set_clip_property`: `PropertyValue` gains `{ property: "channels", value: ChannelMode }`;
  `ClipPropertyKey` gains `"channels"` (reset). `AudioProps` in `ClipView` gains
  `channels: ChannelMode` (`"stereo" | "left" | "right" | "mono" | "swap"`).
- `ProjectView` gains `masterLimiter: boolean`.
- `HistoryLabel` gains `setMasterLimiter`.
- `JobStage` gains `MeasuringLoudness` (samples done / samples) and `AligningTake` (frames
  resampled / frames, voiceover drift correction; comes before `probing` in the stop job).
- `ExportOutcome::Done` gains `loudness: Option<LoudnessMeasurement>` (`None` for exports
  without sound: stills, GIF, a video export of a timeline with no audio stream written).
- `Preferences` (version **4 → 5**) gains `recordingPlayTimeline: boolean` (default `true`), set
  with `setPreferences`. Migration v4 → v5 writes the default.

### 4.2 Types

```rust
/// Loudness of a whole render (EBU R128 / ITU-R BS.1770-4), audio-polish.md §5.2.
/// `None` = not measurable (silence, or everything below the −70 LUFS absolute gate).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LoudnessMeasurement {
    /// Integrated loudness, LUFS (gated).
    pub integrated: Option<f32>,
    /// Loudness range, LU (EBU Tech 3342).
    pub range: Option<f32>,
    /// Maximum true peak of both channels, dBTP (4x, BS.1770-4 Annex 2).
    pub true_peak: Option<f32>,
    /// Highest momentary (400 ms) and short-term (3 s) loudness, LUFS.
    pub max_momentary: Option<f32>,
    pub max_short_term: Option<f32>,
    /// The YouTube target the verdict uses, LUFS (−14; data, so the UI never hard-codes it).
    pub target: f32,
    /// The master volume that would put `integrated` on `target` (linear, clamped to 0..=4);
    /// `None` when within 1 LU of the target or not measurable.
    pub suggested_master_volume: Option<f32>,
    /// `ProjectState.revision` the measurement was made from (the UI marks it stale on change).
    pub revision: u64,                       // session-monotonic, < 2^53 (ADR-0003)
}

/// The live loudness in `audio-levels` (audio-polish.md §5.2.2): the newest reading that became
/// audible in the event's window.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LiveLoudness {
    /// LUFS; `None` until 400 ms / 3 s of audio played, or below −70 LUFS.
    pub momentary: Option<f32>,
    pub short_term: Option<f32>,
    /// Integrated since playback started (gated), LUFS.
    pub integrated: Option<f32>,
    /// Maximum true peak since playback started, dBTP; `None` for silence.
    pub true_peak: Option<f32>,
}
```

`f32` LUFS values are never `±inf`/`NaN` on the wire: the engine maps ebur128's `-inf` (silence)
to `None` (JSON has no infinity).

### 4.3 Events

Changed:

```rust
/// audio-basics.md §4, extended by audio-polish.md §5.1, §5.2.
#[derive(Event)] pub struct AudioLevels {
    /// CHANGED meaning: after the master volume **and the limiter**, before the final clamp.
    /// With the limiter on it stays at or below the ceiling; above 1 only with the limiter off.
    pub master: StereoLevel,
    /// NEW. Largest limiter gain reduction in the window, dB, >= 0 (0 = none, or limiter off).
    pub reduction: f32,
    /// NEW. The newest loudness reading audible in the window (10 Hz); `None` when none became
    /// audible (the UI keeps the last one). The stop event carries `None`.
    pub loudness: Option<LiveLoudness>,
    pub tracks: Vec<TrackLevel>,
}
```

New:

```rust
/// A `measureLoudness` job finished successfully, emitted once just before its `job-finished`
/// `Ok` (the `…Report` pattern of `export-report` and `transcription-report`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct LoudnessReport {
    pub job_id: JobId,
    pub measurement: LoudnessMeasurement,
}
```

Kebab-case: `loudness-report` (ADR-0003). Frequencies unchanged: `audio-levels` ≤ 30 Hz.

## 5. Engine impact

### 5.1 Master stage and limiter (`audio/master.rs`, `audio/limiter.rs`, `audio/oversample.rs`)

```mermaid
flowchart LR
  subgraph MB["MasterBus::render(start, n) - feeder thread or export thread"]
    MIX["mix_block at input cursor<br/>(start + latency .. + n)<br/>tracks, channel mode, pan,<br/>track volume, x master volume"] --> DL[delay line L + D]
    MIX --> DET["8x true-peak detector<br/>(polyphase FIR, linked stereo)"]
    DET --> GC["r = min(1, thr/peak)<br/>min-hold L<br/>release follower (dB, 150 ms)<br/>2 x moving average L/2"]
    DL --> G["x gain (1 when limiter off)"]
    GC --> G
    G --> CL["clamp -1..1"]
    CL --> TAP{{"master peaks, reduction,<br/>loudness meter (feeder only)"}}
  end
  CL --> OUT["AudioBlock [start, start+n) / encoder"]
```

```rust
/// The master stage shared by playback and export (audio-polish.md §5.1). Created with the
/// output's sample rate (allocates its fixed state once); `render` never allocates.
pub struct MasterBus { /* limiter state, scratch [f32; 2 * MAX_RENDER_FRAMES], run cursors */ }

impl MasterBus {
    pub fn new(sample_rate: u32) -> Self;
    /// Look-ahead + detector delay in samples (`L + D`), for tests and logs.
    pub fn latency_frames(&self) -> usize;
    /// Writes the master output of timeline `[start, start + frames)` into `out` (stereo,
    /// `2 x frames`). Contiguous with the previous call iff `start == run_start +
    /// sample_offset(out_index)`; otherwise resets and primes (mixes `latency` frames first).
    /// `levels`: track peaks (from the mix, `latency` ahead: 5 ms, irrelevant for meters),
    /// master peaks and reduction (of this output). `frames` may exceed `MAX_RENDER_FRAMES`
    /// (4096): it then works in sub-blocks.
    pub fn render(&mut self, project: &Project, start: Time, frames: usize,
        sources: &mut dyn PcmProvider, out: &mut [f32], levels: Option<&mut MixLevels>);
    /// A scrub grain: limits `pcm` as one self-contained run (look-ahead inside the buffer:
    /// zero-padded tail, first `latency` outputs dropped), so grains never clip either.
    pub fn limit_grain(&mut self, project: &Project, pcm: &mut [f32]);
}
```

- **`mix_block`** keeps its signature; it stops clamping and its doc says "before the master
  stage". `MixLevels` gains `reduction: f32` (dB) and its `master` is now written by the bus.
  The speech mixdown (`speech.rs`) keeps calling `mix_block` directly (no limiter needed for
  whisper) and clamps itself.
- **Callers:** the feeder's `BlockMaker::next` (one `MasterBus` per output, rebuilt when the
  output's rate changes), `make_grain` (`limit_grain`), `AudioEncoder` (one per export, at the
  project rate). Each owns its bus; no sharing across threads.
- **Gain computer, exactly.** With `x` the mixed input, `p[m]` = max over channels of `|x[m]|`
  and of every oversampled point in `(m − 1, m + 1)`, `r[m] = min(1, thr / p[m])`,
  `h[m] = min(r[m − L ..= m])`, `f[m] = min(h[m], rel[m])` where `rel` rises from the previous
  `f` toward 1 by `exp(−1 / (τ · rate))` in dB and never above `h`, and `g = box_{L/2}(box_{L/2}(f))`.
  The output is `y[m] = x[m − L − D] · g[m]` (gain 1 when `master_limiter` is false, after the
  same delay). **Why the ceiling holds:** the two boxes average `f[k]` for `k` in a window of
  `L − 1` samples ending at `m`; every such `h[k]` is a minimum over a window that contains the
  sample `m − L` that `y[m]` carries, so each averaged value is ≤ `r[m − L]` and so is their
  mean. The min-deque, the two box sums and the delay line are fixed-size rings sized for
  192 kHz at construction.
- **No denormals, no NaN:** the bus sanitises non-finite input samples to 0 before detection (a
  broken decoder must not poison the limiter state), and flushes the release follower to exactly
  1 above −0.0001 dB.
- **Toggle while playing:** the flag is read per block; the detector and delay always run, only
  the applied gain switches, so the audio never jumps in time. Switching on mid-run starts from
  `g = 1` with a full look-ahead of detection: the first peak is already caught.
- **Export parity:** preview and export call the same `render` with different block sizes (256
  vs 1024/1152); the bus is per-sample, so both produce identical samples from the same run
  start (test). A range export starts a run at its `origin`, as playback started at the same
  point does. A full export and a preview started mid-timeline differ only in the limiter's
  release state during the first ≤ 0.5 s when the limiter was working at that point: accepted.
- **Performance:** detection is 8 × 16 multiply-adds per channel per sample (≈ 12 M/s at
  48 kHz): ≈ 1 % of one core.

### 5.2 Loudness (`audio/loudness.rs`, crate `ebur128`)

#### 5.2.1 Wrapper

```rust
/// One EBU R128 meter over a stereo stream (wraps `ebur128::EbuR128`, modes M | S | I | LRA |
/// TRUE_PEAK | HISTOGRAM). Built off the real-time path; `add` does not allocate in
/// HISTOGRAM mode (checked by the counting-allocator test; if a future version does, the
/// wrapper is where we replace it).
pub struct LoudnessMeter { /* ... */ }
impl LoudnessMeter {
    pub fn new(sample_rate: u32) -> Self;
    pub fn reset(&mut self);
    pub fn add(&mut self, stereo: &[f32]);
    pub fn live(&self) -> LiveLoudness;                 // momentary, short-term, integrated, TP
    pub fn measurement(&self) -> LoudnessMeasurement;    // + range, max M, max S (tracked by `add`)
}
pub const YOUTUBE_TARGET_LUFS: f32 = -14.0;
/// `master x 10^((target − integrated)/20)` clamped to 0..=4, `None` within 1 LU.
pub fn suggested_master_volume(master: f32, integrated: Option<f32>) -> Option<f32>;
```

`max_momentary` / `max_short_term` are tracked by the wrapper: after each 100 ms of audio it reads
`loudness_momentary` / `loudness_shortterm` and keeps the maxima (ebur128 reports current values
only).

#### 5.2.2 Live meter (feeder)

- The feeder owns one `LoudnessMeter` at the output rate, `reset()` at each new play session
  (play start, seek), not at loop wraps. Each mixed 1× block's bus output is `add`ed.
- Each time ≥ 100 ms of audio has been added since the last reading, the next `LevelFrame`
  carries `loudness: Some(meter.live())` (the frame is still tagged with its block time, so the
  existing clock-aligned `take_due` decides when it is audible). `take_due` keeps the **newest**
  loudness of the frames it folds. `LevelFrame` stays `Copy` (≈ 20 bytes more).
- Shuttle, scrub and silent rates add nothing (the meter sees only what plays at 1×).
- The tick reporter fills `AudioLevels.loudness` and `reduction` from the folded `MixLevels`.

#### 5.2.3 Whole timeline (`src-tauri/src/loudness.rs`, `engine::audio::loudness::measure_timeline`)

```rust
/// Renders `project`'s timeline (0 .. duration) through a fresh MasterBus at `sample_rate` in
/// blocks of MIX_CHUNK_FRAMES with its own AudioSources, and measures it. Checks `cancel` per
/// block, `progress(done, total)` after each.
pub fn measure_timeline(project: &Project, sample_rate: u32, progress: impl FnMut(u64, u64),
    cancel: &AtomicBool) -> Result<LoudnessMeasurement, Cancelled>;
```

The job snapshots the project (`Arc<Project>`) and its revision, runs on the job pool
(`Priority::Interactive`), emits `loudness-report` then `job-finished`. A second
`measureLoudness` cancels the first. Speed: decode-bound, ≈ 50–100× real time.

Export: `AudioEncoder` owns a `LoudnessMeter`; every block it encodes is `add`ed after the bus;
the measurement goes into `ExportOutcome::Done.loudness`. It measures the PCM handed to the
encoder (AAC reconstruction may add up to a few tenths of a dB of true peak: that is what the
−1 dBTP ceiling is for).

### 5.3 Channel mode (`audio/mix.rs`)

In `mix`, after `sources.read(&voice, pcm)` and before `Gain::apply`: when
`props.channels != Stereo`, map the `n` frames of the scratch in place with `ChannelMode::map`
(one pass over ≤ 1024 frames, no allocation). Scrub grains, export and the speech mixdown get it
through the same `mix` (a left-only mic transcribes better too). Extract audio is unaffected (it
extracts the media, not a clip).

### 5.4 Recording without playback (`src-tauri/src/recorder.rs`, `engine::audio::record`)

- `StartTake` gains `play: bool`. With `play == false` the controller pauses the transport if it
  plays, does **not** start playback, does not mute or change looping, and passes no clock probe
  (`clock: None`).
- `Take` gains `played: bool`. `Take::placement` (replaced by `align_take`, §5.5.3) returns
  `(start: playhead, source_in: 0, ratio: None)` for a take that did not play.
- The writer, file naming, countdown, `recorder-status` and `AddVoiceover` are unchanged.

### 5.5 Drift correction (`engine::audio::record::drift`, stop job)

#### 5.5.1 Collection (recorder thread, non-real-time)

```rust
/// Online least-squares line y = a + b·x (Welford-style co-moment updates on values relative
/// to the first point, f64): O(1) memory, stable over hours of nanosecond timestamps.
#[derive(Debug, Clone, Copy, Default)]
pub struct LineFit { /* n, mean_x, mean_y, c_xx, c_xy, x0, y0 */ }
impl LineFit {
    pub fn add(&mut self, x: f64, y: f64);
    /// (intercept at x = 0, slope); `None` with fewer than 2 points or no x spread.
    pub fn line(&self) -> Option<(f64, f64)>;
    pub fn span_x(&self) -> f64;
}
```

- **Input fit:** for every chunk the writer writes, `add(file_sample_index_of_chunk_start,
  capture_nanos)` (dropped-audio silence keeps indices in step with capture time, so the line
  stays straight).
- **Output fit:** the clock probe changes to return `(Time, u64)`, the audible timeline time
  **and** the monotonic nanos it was computed for (`AudioClock::reading_at(now)` with one `now`),
  instead of reading `monotonic_nanos()` separately. Every poll (≤ 5 ms) of a take that plays
  adds `(nanos, time_flicks)`. Readings of another session are not returned by the probe (the
  run ends at Stop).

#### 5.5.2 The alignment (pure, unit-tested)

With the input line `c(s) = c0 + s·k` (ns per file sample), the output line
`T(n) = T0 + (n − N0)·v` (flicks per ns), the nominal file rate `R`, the playhead `p` and the
latency correction `o`:

```
timeline time of file sample s:  τ(s) = T0 + (c0 + s·k − N0)·v
ratio                             ρ    = k·v·R / FLICKS_PER_SECOND     (1 = no drift)
corrected file:                   sample s' carries input sample s'/ρ, length round(frames·ρ)
timeline time of corrected 0:     τ0   = τ(0) − o
if p >= τ0:   clip.start = p,    source_in = p − τ0   (rounded to a whole sample at R)
else:         clip.start = τ0,   source_in = 0
```

This is `audio-basics.md` §5.5.4 with fitted lines instead of the first reading (the same result
when `ρ = 1` and the fits pass through the first points).

```rust
pub struct Alignment { pub start: Time, pub source_in: Time, pub ratio: Option<f64> }
/// `ratio` is `Some` only when the predicted end drift `|ρ − 1| · duration` is ≥ 1 ms, the output
/// fit spans ≥ 10 s and `|ρ − 1| <= 0.005`. Without an output fit (no playback, or it never
/// became audible) the take is placed as audio-basics.md §5.5.4's fallback did.
pub fn align_take(take: &Take, latency: Time) -> Alignment;
```

All arithmetic is `f64` on values relative to the first point (≤ 2·10^12 ns over 30 min: exact
to < 1 ns), and the final times are converted to flicks with rounding, once.

#### 5.5.3 The correction (stop job)

```rust
/// Resamples the mono f32 WAV at `path` by `ratio` (output frames = round(frames · ratio)) with
/// swresample soft compensation: in and out rate equal, `force_resampling`, filter_size 32,
/// phase_shift 10, linear_interp on, `swr_set_compensation(round(frames·ratio) − frames,
/// frames)` once after init (FFI call: rsmpeg 0.17 has no wrapper). Writes `<stem>.aligning.wav`
/// next to it, then renames it over `path`. Progress per 64 k frames; cancel deletes the temp
/// file and keeps the original. Returns the new frame count.
pub fn resample_take(path: &Path, ratio: f64, progress: impl FnMut(u64, u64),
    cancel: &AtomicBool) -> io::Result<u64>;
```

The stop job becomes: `align_take` → if `ratio` is `Some`: stage `aligningTake`,
`resample_take` (on failure: log a warning, keep the original, place with `ratio: None`) →
stage `probing`, probe → `AddVoiceover(start, source_in)` as today. The job logs `ρ` in ppm,
the fit spans and residual RMS, so a bad device shows up in the log.

#### 5.5.4 Sequence

```mermaid
sequenceDiagram
  participant IN as Input callback (RT)
  participant R as audio-recorder thread
  participant CLK as AudioClock
  participant J as Stop job (job pool)
  participant D as Document

  loop every chunk
    IN-->>R: InputChunk (capture_nanos)
    R->>R: write samples, inputFit.add(index, capture_nanos)
  end
  loop every <= 5 ms while the take plays
    R->>CLK: probe() -> (time, nanos)
    R->>R: outputFit.add(nanos, time)
  end
  Note over R: Stop: finish the WAV, Take { fits, played, playhead }
  R-->>J: Take
  J->>J: align_take(take, latency) -> start, source_in, ratio
  alt ratio is Some (end drift >= 1 ms)
    J->>J: resample_take (stage aligningTake), rename over the WAV
  end
  J->>J: probe WAV (stage probing)
  J->>D: AddVoiceover(start, source_in): one undo step
```

## 6. UI impact

### 6.1 Master strip and limiter (`ui/src/features/audio/`)

- `MasterStrip.tsx` / `LevelMeters.tsx`: the master meter gains a gain-reduction bar (2 px,
  orange, from the top, scale 0 … −12 dB) fed by `reduction` through `meters.ts` (same hold
  1 s and fall-off as the peaks, pure functions `feedReduction` / `decayReduction`).
- `VolumePopover` for the master gets a `footer` slot holding the **Limiter (−1 dBTP)** switch
  (`commands.setMasterLimiter`), checked from `project.masterLimiter`; tooltip explains it.
- `meters.ts`: the clip latch keeps its rule (`peak > 1`), which can now only fire with the
  limiter off.

### 6.2 Loudness (`ui/src/features/audio/loudness.ts`, `LoudnessButton.tsx`, `LoudnessPanel.tsx`)

- `loudness.ts` (store + pure helpers, tested): keeps the last `LiveLoudness` from `audio-levels`
  (ignores `null`), a `playing` flag from `playback-tick` for dimming, the last
  `LoudnessMeasurement` and the running job id; `formatLufs(v)` ("−15.2 LUFS", "— LUFS"),
  `verdict(measurement, revision)` → `{ kind: "onTarget" | "louder" | "quieter" | "silent", db, stale }`.
- `LoudnessButton` in `TimelineToolbar` (inside the right-hand group, before the zoom controls,
  so it sits above the master strip); it shows short-term while playing, integrated after stop.
  Fixed width (tabular digits) so the toolbar does not jitter.
- `LoudnessPanel` (popover, through `usePreviewOccluder` like other popovers): live rows
  (Momentary, Short-term, Integrated since play, True peak with red above −1.0), the **Whole
  timeline** section (Measure loudness / progress / result / verdict / Set master to −14 LUFS /
  stale hint). "Set master…" calls `setMasterVolume(suggested, "commit")`.
- `useJobEvents` handles `loudness-report` (store) and `MeasuringLoudness` progress in the jobs
  toast.

### 6.3 Export result (`ui/src/features/export/`)

`ExportProgress` (done state) and `outcome.ts`: one line with integrated loudness and true peak
plus the verdict, when `outcome.loudness` is present.

### 6.4 Channel mode (`ui/src/features/inspector/AudioSection.tsx`)

A **Channels** select under Pan: options as in §2, `setClipProperty({ property: "channels",
value })`, mixed → "—"; hidden when every selected clip's media has a one-channel audio stream
(`MediaView` audio `channels == 1`). Reset via the existing section reset (key `channels`).

### 6.5 Voiceover panel (`ui/src/features/voiceover/`)

- New switch **Play the timeline while recording** (`recordingPlayTimeline`), above "Play
  timeline sound", which is disabled when it is off.
- `startRecording(timelineSound, playTimeline)`.
- `recorderMachine.ts`: unchanged states; in the `finishing` state the panel shows "Aligning the
  voiceover…" with progress when the stop job reports stage `aligningTake`.

### 6.6 Strings (`en.ts` and `pl.ts`, same change)

| Key (suggested) | English | Polish |
|---|---|---|
| `timeline.limiter` | Limiter (−1 dBTP) | Limiter (−1 dBTP) |
| `timeline.limiterTip` | Keeps the mix from clipping: peaks are held at −1 dB true peak in the preview and the export. | Chroni miks przed przesterowaniem: szczyty są trzymane na −1 dB true peak w podglądzie i w eksporcie. |
| `timeline.limiterReduction` | Limiter: {db} dB | Limiter: {db} dB |
| `history.setMasterLimiter` | Toggle limiter | Przełącz limiter |
| `loudness.button` / `.none` | {value} LUFS / — LUFS | {value} LUFS / — LUFS |
| `loudness.title` | Loudness | Głośność |
| `loudness.momentary` / `.shortTerm` / `.integratedSincePlay` / `.truePeak` | Momentary / Short-term / Integrated (since play) / True peak | Chwilowa / Krótkoterminowa / Zintegrowana (od startu) / True peak |
| `loudness.wholeTimeline` | Whole timeline | Cały projekt |
| `loudness.measure` / `.measureAgain` / `.measuring` | Measure loudness / Measure again / Measuring… | Zmierz głośność / Zmierz ponownie / Mierzę… |
| `loudness.integrated` / `.range` / `.truePeakMax` | Integrated / Loudness range / True peak (max) | Zintegrowana / Zakres głośności / True peak (maks.) |
| `loudness.onTarget` | On target for YouTube (−14 LUFS) | Zgodnie z celem YouTube (−14 LUFS) |
| `loudness.louder` | YouTube will turn it down by {db} dB | YouTube ściszy go o {db} dB |
| `loudness.quieter` | {db} dB quieter than YouTube's target | {db} dB ciszej niż cel YouTube |
| `loudness.silent` | Too quiet to measure | Za cicho, by zmierzyć |
| `loudness.setMaster` | Set master to −14 LUFS | Ustaw master na −14 LUFS |
| `loudness.hardLimiting` | The limiter will work hard; listen for pumping. | Limiter będzie mocno pracował; posłuchaj, czy dźwięk nie „pompuje”. |
| `loudness.stale` | The project changed since this measurement. | Projekt zmienił się od tego pomiaru. |
| `export.loudness` | Loudness: {lufs} LUFS · true peak {tp} dBTP | Głośność: {lufs} LUFS · true peak {tp} dBTP |
| `jobs.measuringLoudness` / `jobs.aligningTake` | Measuring loudness… / Aligning the voiceover… | Mierzę głośność… / Wyrównuję nagranie lektora… |
| `inspector.audio.channels` | Channels | Kanały |
| `…channelStereo` / `Left` / `Right` / `Mono` / `Swap` | Stereo / Left only / Right only / Mono (mix both) / Swap left and right | Stereo / Tylko lewy / Tylko prawy / Mono (oba zmiksowane) / Zamień lewy z prawym |
| `voiceover.playTimeline` | Play the timeline while recording | Odtwarzaj oś czasu podczas nagrywania |
| `voiceover.playTimelineHint` | Off: records at the playhead while the timeline stays still. | Wyłączone: nagrywa w miejscu głowicy, oś czasu stoi. |

## 7. Project file and preferences

- `CURRENT_SCHEMA_VERSION` **16 → 17**. Step `audio_polish_step(value, 17)` (self-contained):
  writes `"channels": "stereo"` into every clip's `audio` object that lacks it and
  `"masterLimiter": true` into the project, sets `schemaVersion`. The bump makes an older app
  refuse a v17 file (`TooNew`) instead of dropping the values on save.
- Fixtures: `crates/app-core/tests/fixtures/project-v17.json` (a clip with `channels: "left"`, one
  with `"swap"`, `masterLimiter: false`): load → save gives the same JSON. The v16 fixture
  migrates with exactly the two defaults added.
- Preferences **4 → 5**: `recordingPlayTimeline` (default `true`), step `v4_to_v5`, the
  `MIGRATIONS` array grows by one; a v4 file round-trips with the default added.

## 8. Performance budget

Reference: the playback.md §11 machine (Windows 11, mid-range iGPU), `--release`.

| Scenario | Budget | Measured by |
|---|---|---|
| `MasterBus::render` (limiter on) + live meter | ≤ 0.15 ms per 256-frame block at 48 kHz (block period 5.3 ms); 0 underruns over 10 minutes of the 1080p30 4-track project | timing test (10 k blocks, `--release`, `#[ignore]`d in debug), playback 5 s log (`underruns`, `ring_min_fill`) |
| Allocations | 0 in `MasterBus::render` and `LoudnessMeter::add` after construction | counting-allocator test (`tests/audio_master_alloc.rs`) |
| Play start latency | + ≤ 1 ms (the prime mixes 5 ms of audio) | preroll log |
| Export | audio throughput ≥ 50× real time with limiter and meter (not the export's bottleneck) | export log (audio thread time) |
| Measure loudness | `long-1080p-h264-5min.mp4` on the timeline in ≤ 6 s | job duration in the log |
| Drift correction | a 30-minute 48 kHz mono take resampled in ≤ 10 s | job log |

## 9. Test plan

**`app-core`** (`cargo test -p app-core`): `ChannelMode::map` table (5 modes × an (L, R) frame);
`PropertyValue::Channels` set on clips with audio only, reset to stereo, carried by `DetachAudio`
and attribute paste, `changes()`; `SetMasterLimiter` undo/redo and no entry when unchanged;
migration 16 → 17 with the v16 fixture; v17 round-trip.

**`engine`** — signals are generated in the tests (no files):

- **Limiter never exceeds the ceiling.** Through `MasterBus` with the limiter on, measure the
  output's true peak with a **reference interpolator** written in the test (32× oversampling,
  windowed sinc, 64 taps per phase) and require ≤ −1.0 dBTP + 0.05 dB, and with `ebur128`'s
  true peak ≤ −1.0 dBTP. Signals: (a) a sine at fs/4 with 45° phase (sample peaks 3 dB below
  the true peak) at +6 dBTP; (b) the sample pattern `+1, +1, −1, −1, …` (true peak √2, +3 dB);
  (c) a 19.5 kHz sine at 44.1 kHz and 48 kHz, amplitude 2.0; (d) full-scale square and sawtooth
  at 1 kHz (Gibbs overshoot); (e) white and pink noise at +12 dB master volume; (f) single-sample
  impulses and steps; each at 44.1, 48 and 96 kHz and for block sizes 256, 1024 and 1152.
  An `#[ignore]` variant runs `audio-song-44k-stereo-2min.mp3` from `CUTFRAME_TEST_MEDIA` at
  +12 dB.
- **Transparency:** a signal whose true peak is ≤ −1.3 dBTP comes out bit-identical (gain exactly
  1, aligned); a 1 kHz sine 3 dB over the ceiling: steady-state gain within 0.05 dB of the needed
  value, THD+N of the output ≤ −60 dB (no zipper noise from the gain path).
- **Alignment (A/V sync):** a click at timeline time `t` lands at output sample
  `samples_before(t)` with the limiter on and off, at the start of a run, after a seek and after
  a loop wrap; `render` of `n` frames in one call equals 256-frame calls (export/preview parity,
  bit-exact); a non-contiguous `start` re-primes; toggling the flag mid-run keeps alignment.
- **Loudness, EBU Tech 3341 (v4, Table 1, stereo cases that can be synthesised):** 1 kHz sine
  (997 Hz in the spec where stated; the test follows the spec text) at −23 dBFS per channel for
  20 s → M, S, I = −23.0 ± 0.1 LUFS; at −33 dBFS → −33.0 ± 0.1; the sequence −36 / −23 / −36 dBFS
  (10 / 60 / 10 s) → I = −23.0 ± 0.1; −72 / −36 / −23 / −36 / −72 dBFS (10 / 10 / 60 / 10 / 10 s)
  → I = −23.0 ± 0.1 (gates); −26 / −20 / −26 dBFS (20 / 20.1 / 20 s) → I = −23.0 ± 0.1. True-peak
  cases with analytic peaks (signals (a) and (b) above, below the ceiling and with the limiter
  off): within +0.2 / −0.4 dB (the Tech 3341 true-peak tolerance). The backend checks the exact
  levels and durations against the published PDF while writing the tests.
- **Loudness range, EBU Tech 3342 (Table 1, synthetic cases):** two-level sine sequences
  (e.g. −20 / −30 dBFS, 20 s each → LRA 10 ± 1 LU) as listed in the spec.
- **Live meter:** level frames carry a reading per 100 ms; `take_due` keeps the newest; the
  meter resets per session, not per loop wrap; `-inf` becomes `None`.
- **Measurement:** `measure_timeline` of a fixture project with a −23 dBFS sine clip reports
  −23.0 ± 0.1 LUFS; `suggested_master_volume` table (on target → `None`, −20 → ×2.0 clamped to 4,
  louder → < 1).
- **Channel mode in the mixer:** a `Constant` provider (1.0 L, 0.5 R) through each mode, then
  pan; scrub grains too.
- **Drift:** `LineFit` against a closed-form fit; numerical stability with nanosecond values over
  2 hours. `align_take` with a **synthetic skewed clock**: input at 48,000 × (1 + 50·10⁻⁶) Hz and
  output at nominal (and the reverse, −80 ppm), ±1 ms uniform jitter on both timestamp sets,
  30 minutes of points → `ρ` within 0.5 ppm of the truth, the timeline time of the last corrected
  sample within 1 ms of the truth, placement equal to `place_take`'s table when `ρ = 1`;
  thresholds (short take, < 1 ms predicted drift, implausible ratio → `None`). `resample_take`:
  a 10-minute click train (one click per second) at a known ratio of 1.0001 → every click within
  ±1 sample of its expected position, length `round(frames·ratio)`, cancel keeps the original.
  End to end: `SyntheticInput` run with a skewed sample clock through the recorder thread and the
  stop job's alignment (no device).
- **Paused recording:** a take with `play: false` → `(playhead, 0, None)`, no clock probe called,
  the transport never plays.
- **Allocation:** counting allocator over `MasterBus::render` (limiter on, off, re-prime) and
  `LoudnessMeter::add`.

**`src-tauri`**: `set_master_limiter` through the IPC test harness (project view, history
label); `measure_loudness` job with `FakeHost`: report before `job-finished`, cancel by a second
call, revision in the report; export tests: `ExportOutcome::Done.loudness` present for an audio
export, `None` for a still; recorder controller with the fake input: `play_timeline: false`
never touches the transport and places at the playhead; preferences v4 → v5.

**`ui`** (Vitest): `loudness.ts` (format, verdict, stale by revision, keep last live value),
`meters.ts` reduction hold/fall, `LoudnessPanel` (measure → progress → result → "Set master"
sends `setMasterVolume(v, "commit")`), master popover limiter switch, `AudioSection` channels
(hidden for mono media, mixed "—"), Voiceover panel play-timeline switch disabling the sound
switch and passing both flags, i18n parity of `pl.ts`.

**e2e** (`pnpm e2e`, `CUTFRAME_TEST_MEDIA`): toggle the limiter and undo; set a clip's channels
to Left only, save, reopen; Measure loudness on `audio-song-44k-stereo-2min.mp3` shows a value
and a verdict; an audio-only export shows the loudness line. Recording without playback: skipped
without an input device; with one, records 2 s with the switch off and checks the clip starts at
the playhead.

**Manual** (owner's PC, before the release tag): listen to a loud music clip at +12 dB master with
the limiter on (no audible distortion or pumping at ≤ 3 dB reduction; the reduction bar moves);
compare preview and exported file by ear; build a 30-minute timeline (six copies of
`long-1080p-h264-5min.mp4` with a click track on an audio track; looping is off during takes),
record a 30-minute take with a USB microphone next to the speakers, and check that the last
click in the take lines up with the timeline click within ±10 ms (waveform zoom); the log shows
the measured ppm.

## 10. Diagrams

### 10.1 Playback with the master stage and meters

```mermaid
sequenceDiagram
  participant F as audio-feeder
  participant MB as MasterBus
  participant LM as LoudnessMeter
  participant LR as level ring
  participant CB as output callback (RT, unchanged)
  participant RT as render thread (tick reporter)
  participant UI as meters + loudness stores

  F->>MB: render(project, s, 256, sources, block, levels)
  alt start is not contiguous (play, seek, loop wrap)
    MB->>MB: reset + prime: mix [s, s+latency)
  end
  MB->>MB: mix [s+latency, ...), detect, gain, delay, clamp
  MB-->>F: block [s, s+256), master peaks, reduction
  F->>LM: add(block)
  F->>CB: AudioBlock via output ring (time s: no offset)
  F->>LR: LevelFrame(levels, loudness every 100 ms)
  loop each tick, <= 30 Hz
    RT->>LR: take_due by clock.now()
    RT-->>UI: audio-levels { master, reduction, loudness, tracks }
  end
```

### 10.2 Measure loudness

```mermaid
sequenceDiagram
  actor U as User
  participant UI as Loudness panel
  participant IPC as src-tauri
  participant J as Job pool
  U->>UI: Measure loudness
  UI->>IPC: measureLoudness()
  IPC->>J: snapshot Arc<Project>, revision
  IPC-->>UI: JobId
  loop blocks of 1024
    J->>J: MasterBus::render, LoudnessMeter::add
    J-->>UI: job-progress (measuringLoudness)
  end
  J-->>UI: loudness-report { measurement }
  J-->>UI: job-finished Ok
  U->>UI: Set master to -14 LUFS
  UI->>IPC: setMasterVolume(suggested, commit)
  IPC-->>UI: project-changed (revision + 1: measurement stale)
```

### 10.3 Recorder states (audio-basics.md §10.3 extended)

```mermaid
stateDiagram-v2
  [*] --> Closed
  Closed --> Monitoring: openRecorder
  Monitoring --> Countdown: Record (UI only)
  Countdown --> Monitoring: Escape
  Countdown --> RecordingPlaying: startRecording(play = true)
  Countdown --> RecordingPaused: startRecording(play = false)
  RecordingPlaying --> Finishing: stopRecording / device lost
  RecordingPaused --> Finishing: stopRecording / device lost
  RecordingPlaying --> Monitoring: discardRecording
  RecordingPaused --> Monitoring: discardRecording
  state Finishing {
    [*] --> Aligning: drift >= 1 ms
    [*] --> Probing: otherwise
    Aligning --> Probing
  }
  Finishing --> Monitoring: job-finished
  Monitoring --> Closed: closeRecorder / device lost
```

## 11. Task breakdown

Order: B1 → F1 → B2 → F2 → B3 → F3 → B4 → F4. Each step is its own commit with `pnpm check`;
IPC steps run `pnpm bindings` and tell `frontend` exactly what changed (the lists below).

**backend**

1. **B1 Model, migration, commands.** `ChannelMode` + `ChannelMode::map`, `AudioProps.channels`,
   `PropertyValue::Channels` / `PropertyKey::Channels` (+ reset, detach, paste),
   `Project.master_limiter`, `SetMasterLimiter`, `HistoryLabel::SetMasterLimiter`, schema 17
   step + fixtures. IPC: `set_master_limiter(enabled: bool)`, `ProjectView.masterLimiter`,
   `ClipView.audio.channels`, `ClipPropertyKey "channels"`; `pnpm bindings`.
2. **B2 Master stage.** `audio/oversample.rs` (8× polyphase detector), `audio/limiter.rs`
   (gain computer, delay), `audio/master.rs` (`MasterBus`: read-ahead, prime, contiguity,
   `limit_grain`); `mix_block` stops clamping (speech clamps itself); channel mode in `mix`;
   feeder, grains and `AudioEncoder` use the bus; `MixLevels.reduction`; `AudioLevels.reduction`
   and the new `master` meaning. Limiter, alignment, parity and allocation tests.
3. **B3 Loudness.** `ebur128 = "0.1"` in the workspace (MIT; `cargo deny --all-features check`),
   `audio/loudness.rs` (`LoudnessMeter`, `suggested_master_volume`, `measure_timeline`), live
   readings in `LevelFrame` / `take_due`, `AudioLevels.loudness` + `LiveLoudness`,
   `measure_loudness` command + job + `JobStage::MeasuringLoudness` + `LoudnessReport`
   (`loudness-report`), `LoudnessMeasurement`, `ExportOutcome::Done.loudness`. EBU 3341/3342
   tests; `pnpm bindings`.
4. **B4 Recorder.** `start_recording(timeline_sound, play_timeline)`, `StartTake.play`,
   `Take.played`, the clock probe returning `(Time, u64)`, `LineFit`, the fits in the writer,
   `align_take` (replaces `Take::placement`, keeps `place_take` as the `ρ = 1` reference for the
   tests), `resample_take` (swresample compensation), `JobStage::AligningTake` in the stop job,
   preferences v5 `recordingPlayTimeline`. Drift and paused-take tests; `pnpm bindings`.

**frontend**

1. **F1 Channels and limiter switch:** `AudioSection` Channels select; master popover limiter
   switch (`setMasterLimiter`); history label strings.
2. **F2 Reduction bar:** `meters.ts` reduction, the master meter's bar (after B2).
3. **F3 Loudness:** `loudness.ts`, `LoudnessButton` in the timeline toolbar, `LoudnessPanel`
   (`measureLoudness`, `loudness-report`, `setMasterVolume` commit), jobs-toast stage, export
   finished line (`ExportOutcome.done.loudness`).
4. **F4 Voiceover:** play-timeline switch (`recordingPlayTimeline` via `setPreferences`),
   `startRecording(timelineSound, playTimeline)`, "Aligning the voiceover…" from the stop job's
   stage. Every string of §6.6 in `en.ts` and `pl.ts` with its step.

**devops:** nothing beyond `cargo deny` passing with `ebur128` (run by backend in B3).

**orchestrator:** catalog rows (F2.82, F2.83, F2.78 and new rows for the limiter and the
loudness measurement); `docs/architecture/09-audio-and-playback.md` (master stage, read-ahead,
live loudness, drift correction) and `05-ipc-contract.md` updated by the implementing agents.

## Risks

- **`ebur128` allocating in `add`:** guarded by the counting-allocator test; the feeder is not
  the real-time callback, so a rare allocation there is a performance bug, not a glitch.
  Replacement path: our own BS.1770 code behind the same wrapper.
- **AAC adds intersample overs** above −1 dBTP on very dense material (a few tenths of a dB);
  that is the reason for the −1 dBTP headroom and is accepted.
- **Limiter state at run starts:** a play start or range export in the middle of heavy limiting
  starts from gain 1 (primed, so no over, but the release history differs from a full play for
  up to ≈ 0.5 s). Accepted.
- **Bad device timestamps:** the drift fit rejects implausible ratios; the log shows ppm and
  residuals; the latency preference still covers a constant offset.
- **swresample compensation** is only active when a resampler exists: `force_resampling` must be
  set, or the call silently does nothing (the click-train test catches it).

## Open questions for the user

1. The limiter is switched **on** for existing projects too. It changes only peaks above −1 dBTP;
   do you want old projects to stay exactly as they were instead (off after migration)?
2. Should the integrated value in the live meter keep counting across play starts until you
   reset it (a reset button), instead of starting over at each play?
3. Is a fixed −14 LUFS target right, or do you also publish elsewhere (for example Instagram or
   TikTok, which aim louder) and want to pick the target?
