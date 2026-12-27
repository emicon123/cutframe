# 09 — Audio and playback clock

> **Audience:** `backend` (engine) and anyone who touches sound, the transport or A/V sync. How
> audio reaches the device, which thread may do what, and how the picture follows the sound. The
> render-thread side of playback (frame choice, preroll, scheduler) is in
> [07](07-preview-and-render.md) §4; the spec is `docs/design/playback.md`.

---

## 1. What exists

Pressing Space plays the timeline with sound (task 0330). The **audio device is the master clock**:
the real-time callback publishes which timeline time reaches the DAC and when, and the render thread
picks the frame for that time. Without an output device the same path runs on wall-clock pacing.

| Piece | Where | State |
|---|---|---|
| Transport atomics | `crates/engine/src/transport.rs` (`TransportShared`) | implemented |
| Transport state machine, `Playback`, audio seam | `crates/engine/src/playback/` ([07](07-preview-and-render.md)) | implemented |
| Clock samples, seqlock, `ClockSource` | `crates/engine/src/playback/clock.rs` | implemented |
| Feeder thread, `AudioEngine` handle, stream lifecycle | `crates/engine/src/audio/feeder.rs` | implemented |
| Ring and `AudioBlock` | `crates/engine/src/audio/ring.rs` | implemented |
| Real-time callback | `crates/engine/src/audio/callback.rs` (`OutputCallback`) | implemented |
| Mixer (shared with export), `MixLevels` | `crates/engine/src/audio/mix.rs` (`mix_block`) | implemented |
| Clip effects, track strips, ducking | `crates/engine/src/audio/fx/` (`FxRack`) | implemented (0730, section 6.5) |
| Master stage: read-ahead true-peak limiter (−1 dBTP), final clamp | `crates/engine/src/audio/master.rs` (`MasterBus`), `limiter.rs`, `oversample.rs` | implemented (0611 B2, section 6.2) |
| Level meters: level ring, `take_due`, `AudioEngine::take_levels`, `audio-levels` | `crates/engine/src/audio/levels.rs`, `src-tauri/src/preview/mod.rs` (`LevelThrottle`) | implemented (0610 B2) |
| Loudness (EBU R128 via `ebur128`): live meter, export measurement, `measureLoudness` job | `crates/engine/src/audio/loudness.rs` (`LoudnessMeter`, `measure_timeline`), `src-tauri/src/loudness.rs` | implemented (0611 B3, section 6.3) |
| Audio readers, `AudioSources` | `crates/engine/src/audio/reader.rs` | implemented |
| Audio pace per voice: `AudioPace`, `TimeStage` (speed, pitch, reverse) | `crates/engine/src/audio/stretch.rs`, `reader.rs` (`PacedVoice`) | implemented (0370) |
| Sound of speed curves: `CurveVoice`, `CurveStage` | `crates/engine/src/audio/curve.rs`, `reader.rs` (`PacedVoice`) | implemented (0640 B3, section 7.1) |
| Voiceover recorder: input callback, `audio-recorder` writer thread, clock fits, `align_take`, `resample_take` | `crates/engine/src/audio/record.rs`, `record/drift.rs`, `src-tauri/src/recorder.rs` | implemented (0610 B4, drift and paused takes 0611 B4) |

## 2. Threads and data flow

```mermaid
flowchart LR
  main["main thread: transport commands via Playback"]
  shared["TransportShared (atomics)"]
  feeder["audio-feeder: cpal stream owner, audio readers, MasterBus (mix_block + limiter)"]
  ring["rtrb ring: 64 AudioBlocks"]
  cb["cpal callback (real-time): copy, convert, publish clock"]
  cell["ClockCell (seqlock)"]
  render["preview-render: clock.now(), frame choice"]
  dev["WASAPI default device (shared mode)"]
  main --> shared
  main -- "AudioCommand" --> feeder
  feeder --> ring
  ring --> cb
  cb --> dev
  cb --> cell
  cell -. "read" .-> render
  shared -. "read" .-> feeder
  shared -. "read" .-> cb
```

| Thread | May | Must not |
|---|---|---|
| `audio-feeder` (above-normal priority on Windows, `USER_INTERACTIVE` QoS on macOS) | allocate, lock, do I/O, decode, mix; create and drop the `cpal` stream (it is not `Send`) | block the main thread |
| cpal callback (WASAPI; CoreAudio on macOS) | pop blocks, copy, convert channels and sample format, write atomics, read `Instant` | allocate, lock, do I/O or log (CLAUDE.md rule 4) — a counting-allocator test enforces it |
| `preview-render` | read the clock (`ClockSource::now`), set `started` when preroll is done | wait for audio |

## 3. Blocks, ring and callback

- `AudioBlock` is `Copy` and fixed size: 256 stereo `f32` frames plus `seek_gen`, epoch, session,
  timeline `time`, frame count and flags (grain, end). The `rtrb` ring holds `RING_BLOCKS = 64`
  (about 340 ms at 48 kHz); the feeder keeps `TARGET_FILL_BLOCKS = 16` (about 85 ms) queued.
- `OutputCallback::process` writes silence until `started` (except scrub grains), drops blocks of
  an older seek generation or session, converts stereo to the device's channels (mono: average; more
  than two: L, R, zeros) and sample format (`f32`, `i16`, `i32`, `u16`), counts underruns, and
  publishes one `ClockSample` per buffer for its first real frame. Grains never publish the clock.
- Block times come from the block index in integer flicks (14,700 per sample at 48 kHz, 16,000 at
  44.1 kHz; `i128` rounding for other rates), so long playback cannot drift.

## 4. The clock

- `ClockCell` is a seqlock: the callback never waits, the render thread retries a torn read.
- `ClockSource::now()` returns `ClockReading { time, seek_gen, epoch, rate, ended }`: the sample's
  time plus `(now − at_dac) × rate` in integer flicks, clamped to the last real sample, so an underrun
  freezes the picture instead of letting it run ahead of silence. `None` until the first sample of a
  run is audible (preroll).
- `(seek_gen, epoch)` names one continuous run; the epoch changes at every play start, rate change
  and loop wrap and never repeats. An internal session counter separates play after pause from
  stale blocks, so play does not need a new seek generation.
- **No device:** the feeder drives the same callback into a scratch buffer at wall-clock pace (30 ms
  ahead), so loop, end, preroll and underrun behave identically and the render thread keeps one
  clock for the engine's life.

## 5. Stream lifecycle and failures

| Event | Behaviour |
|---|---|
| Feeder start | looks up the default device once (the first lookup costs about 250 ms), opens nothing |
| Play or scrub | opens the default device in shared mode (its mix format and buffer size) if closed |
| 10 s after the last pause or scrub | the stream closes; a new default device is used next time |
| Device removed or invalidated | error flag → `AudioEvent::DeviceLost` → the transport pauses and ticks; next play reopens |
| No output device | null output on wall-clock pacing, one warning |
| Underrun | silence for the gap, clock frozen, `underruns` counted (present-rate log) |
| Offline media or decode error in a voice | that voice is silent, logged once per media |

## 6. Mixer and readers

- `mix_block(project, start, frames, sample_rate, sources, out, levels)` mixes every clip with
  `audio` props on an unmuted track with `volume > 0` (a track at 0 is skipped and not read) (main-track video clips with audio included; hidden tracks still sound;
  voices faster than 4x, `MAX_SOUNDING_SPEED`, are skipped and not even read):
  gain `volume_at(local) × linear fade`, evaluated at the ends of pieces and ramped per sample.
  Pieces end at the fade knees, at every volume keyframe (its first sample: keyframes are
  sample-accurate) and, inside an animated (non-hold) volume segment, every 64 frames, so eased
  curves and keyframed volume under a fade stay within 0.1 dB of the per-sample value; a `hold`
  segment keeps its value up to the next keyframe's sample (task 0520). The cut points come from
  binary searches over the sorted keyframes: no allocation. Sample-accurate clip boundaries.
  The gain path (0610, `design/audio-basics.md` §5.1; 0611 `design/audio-polish.md` §5.3): voice
  PCM → channel mode (`AudioProps.channels`, `ChannelMode::map`: stereo, left or right on both
  sides, mono `(L + R) / 2`, swap) → × (clip volume × fade, ramped) × pan
  (`AudioProps::pan_gains`: capped equal-power balance, exactly unity at the centre) × track
  volume → sum → × `Project.master_volume` → master peak. `mix_block` does **not** clamp (0611):
  playback (at the device rate), export (0390) and audio-only export (at the project rate) call
  it through the master stage (section 6.2), which limits and clamps; the transcription mixdown
  calls it directly with `MIX_CHUNK_FRAMES = 1024` and clamps itself.
- **Meters (0610 B2):** with `Some(&mut MixLevels)` the block's peaks are written: `master`
  (L, R; from `MasterBus::render` after the limiter, before the clamp: above 1 only with the
  limiter off), `reduction` (the limiter's largest gain reduction, dB, 0611 B2), `loudness`
  (the feeder's newest live reading, 0611 B3; `merge` keeps the newer) and up to `MAX_METERED_TRACKS = 32`
  `(TrackId, peak)` for tracks with a voice that sounded (a track's clips never overlap, so the
  maximum over its voices' post-gain peaks is the peak of its sum). `MixLevels` is `Copy` and
  fixed-size, so the mixer still never allocates. The feeder pushes one `LevelFrame` (session,
  seek generation, epoch, block time, levels) per mixed 1x block into a second `rtrb` ring of 128
  frames (a full ring drops the new frame). `AudioEngine::take_levels` (through
  `AudioSink::take_levels`) folds the frames the **clock** says are audible (same session and
  seek generation; an older epoch, or the same epoch with `time <= reading.time`) and drops stale
  ones. The tick reporter on the render thread (`report_ticks`, ≤ 60 Hz while playing) calls it
  and `LevelThrottle` emits `audio-levels` at most every 33 ms, plus one silent event on the tick
  that reports the stop. The output callback, `AudioBlock` and the clock are unchanged.
- `AudioReader` decodes one audio stream with its own `AVFormatContext`, resamples to stereo `f32`
  with `swresample` (mono plays on both channels at full level), seeks sample-accurately (decoding
  from 200 ms before the target, honouring `origin`). `AudioSources` reuses a reader across split
  points and pre-seeks a second one for jump cuts; at most 16 readers, idle ones close after 5 s.
  Both work on any thread.
- Each chunk asks the provider for `n` frames from `clip.source_time(t)` of its first frame at the
  voice's `AudioPace` (section 7). Scrub grains use `mix_scrub`: every voice at 1x forward from its
  source time, no stage; the grain then goes through `MasterBus::limit_grain` (one self-contained
  limiter run, so grains never clip either).
- Shuttle rates other than 1x produce silent blocks with advancing (or decreasing) time, so the
  clock still runs. Scrub seeks play an 80 ms grain with 5 ms fades, at most one per 40 ms.

### 6.1 Extract audio (0610 B3)

`src-tauri/src/extract_audio.rs`: `extractAudio(media)` checks the items on the main thread (audio
stream and duration known), then a pool job decodes each with the playback `AudioReader` from
media time 0 for the media duration at the stream's rate and writes 16-bit stereo WAV with
`engine::audio::wav::extract_wav` (`hound`), so file sample 0 is media time 0. The folder comes
from `src-tauri/src/generated_media.rs` (`Locations::dir`: `<project folder>/<project stem>
audio/`, else `<Music>/Cutframe/`, else `<app data>/media/`; `reserve_path` adds ` (2)`, ` (3)`
and creates the file so parallel jobs never share a name). The files are fingerprinted and probed
with the import code and added with `Batch(ExtractAudio, [AddMedia])` through `edit_when_idle`;
content already in the project is `alreadyImported` and its copy deleted; cancel deletes every
file written.

**Text to speech** (task 0720, `src-tauri/src/tts.rs`) uses the same folder and import code for the WAV
files the system voices write, one per distinct text, and adds them with one `AddSpeech`.

**Speech mixdown** (`crates/engine/src/speech.rs`): `speech_blocks` mixes the timeline at 16 kHz mono in
blocks; transcription collects them, and `speech_envelope` reduces them to RMS in dBFS per 10 ms for
silence detection (task 0720, design `speech-tools.md` §4.2). It runs on a job's thread, never on the
audio thread.

**Onsets** (`crates/engine/src/beats.rs`, task 0740, design `beats.md` §4.1): `onset_strength` runs the
same blocks of a single clip through a short FFT and keeps one value per 10 ms, the spectral flux, for the
beat tracker in `app_core::beats`.

**Sync by audio** (`crates/engine/src/audio_sync.rs`, task 0810, design `audio-sync.md` §3): `SyncSound`
keeps the same blocks of a single clip at 8 kHz with the changes of its level in 12 bands; `find_offset`
says where one lies in another, by cross-correlation of the levels and then GCC-PHAT on the waves.

### 6.2 Master stage and limiter (0611 B2, `design/audio-polish.md` §5.1)

`MasterBus` (one per output on the feeder, per export, per loudness measurement; never shared)
wraps `mix_block`: mix → master volume → **true-peak limiter** → clamp −1..=1. Preview and export
run the same per-sample code, so any block size gives the same samples from the same run start.

- **Read ahead, do not delay.** The bus keeps its input cursor `latency` frames ahead of its
  output: the block it returns for `[s, s + n)` is the limited audio of `[s, s + n)`, computed
  from the mix of `[s + latency, s + latency + n)`. A run starts with a *prime* (the bus mixes
  `[s, s + latency)` once). The limiter therefore adds no offset: block times, the clock, the
  level ring and the export's `pts` are unchanged. A call is contiguous iff its `start` is where
  the previous one ended; otherwise (play, seek, loop wrap, return to 1x, a new export) the bus
  resets and primes; `Feeder::start` also resets it for every new session. The feeder rebuilds
  the bus when the output's rate changes.
- **Detector** (`oversample.rs`): 8x polyphase FIR, 8 phases × 64 taps of a Kaiser-windowed
  sinc (β 5), eight points per sample interval at odd sixteenths, within 0/+0.04 dB up to
  0.47 fs; 32 samples of delay. The design's 16 taps under-read 19.5 kHz at 44.1 kHz by 1.7 dB
  and 32 taps full-band noise by 0.3 dB, so 64 taps (≈ 50 M multiply-adds/s at 48 kHz).
- **Gain computer** (`limiter.rs`, linked stereo): per sample `p` = max of the sample and the
  detector points of the intervals on both sides; `r = min(1, thr / p)` with `thr` = −1 dBTP −
  0.15 dB guard; min-hold over `L + 2S` (`L` = 5 ms rounded to an even count, `S` = 32 samples on
  each side of a peak); release follower in the log domain (instant down, τ = 150 ms up, exactly
  1 above −0.0001 dB); two moving averages of `L/2` (an S-shaped attack). The audio is delayed by
  `32 + L − 1 + S` frames (303 at 48 kHz, 6.3 ms of read-ahead): every gain averaged near a peak
  is at most what the peak needs, so the ceiling holds by construction. Non-finite input counts
  as 0. Off (`Project.master_limiter` false, read per block) the gain is 1 after the same delay,
  so toggling while playing never moves the audio; off = the old hard clamp.
- **Measured** (`master/tests.rs`, a 32x / 64-tap reference interpolator): quarter-rate and
  19.5 kHz sines at +6 dBTP, `+1 +1 −1 −1`, square and sawtooth, white and pink noise at +12 dB,
  impulses and steps at 44.1, 48 and 96 kHz all stay at or below −1.03 dBTP; a signal under
  −1.3 dBTP passes bit for bit; a 1 kHz sine 3 dB over is held within 0.05 dB with THD+N under
  −60 dB. `tests/audio_master_alloc.rs`: no allocation per block, on, off and across re-primes.
  The `ebur128` true peak (4x) of every limited test signal is within its +0.2 dB tolerance of the
  ceiling.

### 6.3 Loudness (0611 B3, `design/audio-polish.md` §5.2)

`LoudnessMeter` (`audio/loudness.rs`) wraps `ebur128::EbuR128` (MIT, 0.1) over stereo in modes
M | S | I | LRA | TRUE_PEAK | **HISTOGRAM** (fixed memory). `add` feeds the frames in pieces cut
at 100 ms boundaries; at each boundary it reads momentary and short-term loudness and keeps their
maxima (ebur128 reports only current values) and returns true (a reading was taken). `live()`
gives `LiveLoudness` (M, S, I, true peak), `measurement()` gives `LoudnessMeasurement` (I, LRA,
true peak, max M, max S). `-inf` and anything below the −70 LUFS absolute gate become `None`;
true peak is the maximum of both channels in dBTP, `None` for silence. `add` and `live` do not
allocate (`tests/audio_master_alloc.rs`). Tests (`loudness/tests.rs`) synthesise EBU Tech 3341
(2023) cases 1–5, 9 and 12 (±0.1 LU), true-peak cases 15–19 (+0.2/−0.4 dB) and Tech 3342 LRA cases
1–4 (±1 LU) at 48 kHz.

- **Live (feeder):** the feeder owns one meter at the output rate (rebuilt with the bus), reset in
  `Feeder::start` (play, seek: each session; not at loop wraps). Every mixed 1x block's bus output
  is added unless the output is muted (recording without timeline sound); when `add` took a
  reading, that block's `LevelFrame` carries `loudness: Some(meter.live())`. `take_due` and
  `LevelThrottle` fold frames with `MixLevels::merge`, which keeps the newest reading, so
  `audio-levels.loudness` is the newest audible reading (≈ 10 Hz) or `None`. Shuttle, scrub and
  silent rates add nothing.
- **Export:** `AudioEncoder` owns a meter and adds every block it hands to the encoder (after the
  master stage); `ExportSummary.loudness` (audio-only and video exports; `None` for stills and
  GIF) becomes `ExportOutcome::Done.loudness` with the project's master volume and the revision
  `start_export` took the snapshot at.
- **Whole timeline:** `measure_timeline(project, rate, progress, cancel)` mixes `0 .. duration`
  through a fresh `MasterBus` and `AudioSources` in 1024-frame blocks (no encoding).
  `src-tauri/src/loudness.rs` runs it as the `measureLoudness` job (`Priority::Interactive`,
  stage `measuringLoudness`, samples done / samples) on the snapshot and revision taken together
  (`AppState::snapshot_at_revision`); `LoudnessSlot` cancels a running measurement when another
  starts. `loudness-report` comes before `job-finished` `Ok`.
- **Verdict data:** `YOUTUBE_TARGET_LUFS = −14`; `suggested_master_volume(master, I)` =
  `master · 10^((−14 − I)/20)` clamped to 0..=4, `None` within 1 LU or without `I`. Both travel in
  the IPC `LoudnessMeasurement` (`target`, `suggestedMasterVolume`), so the UI never hard-codes
  them.

### 6.4 Voiceover recording (0610 B4, 0611 B4)

Design `audio-basics.md` §5.5, `audio-polish.md` §5.4–5.5. Two threads besides the transport:

- **Input callback** (`InputCallback`, cpal's real-time input thread): converts `f32`/`i16`/`i32`/
  `u16` samples to `f32`, picks the channel (`mix` = average of 1 and 2, `first`, `second`; a
  mono device always uses its only input), and pushes fixed 512-frame `InputChunk`s into an
  `rtrb` ring with the capture time of their first frame (`InputCallbackInfo` capture timestamp,
  mapped onto `monotonic_nanos()`). A full ring drops the chunk and counts the frames, carried
  as `dropped_before` on the next chunk. No allocation, lock or I/O
  (`crates/engine/tests/audio_input_callback_alloc.rs` counts allocations).
- **`audio-recorder` writer thread** (`Recorder`, owns the device through a boxed guard): drains
  the ring every 5 ms, tracks the input peak, emits `RecorderStatus` at most every 33 ms and on
  every state change, and while a take runs writes mono `f32` WAV with `hound` from the chunk
  that holds `start_nanos` (earlier samples skipped, so `c0` = capture time of file sample 0),
  dropped frames as silence (problem `droppedAudio`, sync kept), flushing the header once a
  second. It keeps two `LineFit`s (`record/drift.rs`: online least squares on values relative to
  the first point and a nominal slope, O(1) memory): the **input fit** gets (file index of each
  written chunk, its capture ns), the **output fit** (for a take that plays) gets every advancing
  reading of the `ClockProbe`, which returns the audible time and the `monotonic_nanos` it was
  computed for (`AudioSink::audible_now`, one `now`); frozen readings (underrun, end) are
  skipped. A device error (`error` flag set by cpal's error callback) finishes
  the take, hands it over as `TakeEnded` and closes (`deviceLost`). The backend is a trait
  (`InputBackend`: `CpalInput`, `SyntheticInput` for tests and the e2e build with
  `CUTFRAME_E2E_SYNTHETIC_INPUT`).

`drift::align_take(take, latency)` places the take:

- A take that did not play (`play_timeline` off) goes at the playhead from file time 0.
- When both fits span at least 10 s and the drift `ρ = k·v·R / FLICKS_PER_SECOND` (`k` ns per
  file sample, `v` flicks per ns) is within 0.5 %, the timeline time of file sample 0 is
  `τ0 = T(c(0)) − latency` from the fitted lines; the clip starts at `p` with `source_in = p − τ0`
  (whole samples), or at `τ0` with `source_in` 0. `ratio = ρ` when `|ρ − 1| · duration ≥ 1 ms`.
- Otherwise `place_take(c0, T1, N1, p, latency, rate)` with the output fit's first point (the
  first reading; without one `(p, start_nanos)`), exactly the 0610 placement.

`drift::resample_take(path, ratio, …)` stretches the WAV evenly with swresample's soft
compensation (equal rates, forced resampling, filter 32, phase shift 10, linear interpolation,
`swr_set_compensation(out − in, out)` once through FFI) into `<stem>.aligning.wav`, pads or cuts
to exactly `round(frames · ρ)` and renames it over the take; cancel deletes the temporary file.
Measured: the stretched tone stays within half a sample of `s'/ρ` over 10 s.

`src-tauri/src/recorder.rs` (`RecorderSlot` in `AppState`) is the controller: `startRecording`
pauses, targets the timeline, turns loop off (restored after the take), sets the feeder's
transient `set_output_muted` flag when the timeline sound is off (mixed blocks zeroed, meters
read silence), starts the take, then plays. With `playTimeline: false` it only pauses: no
target, loop or mute change, no clock probe, no play, and the end of the take changes nothing.
`stopRecording` (and `TakeEnded`) pause, restore and start the add job: `align_take`, then, when
`ratio` is set, `resample_take` (stage `aligningTake`; a failure keeps the original and logs a
warning; cancel ends the job `cancelled`), then `probing`: probe the WAV with the import code,
`AddVoiceover` on a new "Voiceover N" track through `edit_when_idle` (`recordVoiceover`, one undo
step), `media-added`. The job logs the drift in ppm, the fit spans and residuals. A take the job
cannot add stays on disk and is logged.

### 6.5 Effects, strips and ducking (0730, `design/pro-audio.md` §4)

The full gain path of `mix_block`: voice PCM → channel mode → **clip chain** (noise reduction, pitch,
enhancement, equaliser, compressor, voice effect) → clip volume × fade (shaped by `FadeCurve`) × pan →
sum of the track → **track strip** (equaliser, compressor, ducking) → track volume × pan → sum.
It works in pieces of `MIX_CHUNK_FRAMES`. With a ducked track the others are mixed first, and their sum
without `Ignore` tracks drives the ducking.

- Filters, envelopes and delay lines live in one `FxRack` per `AudioSources`, lent to the mixer
  (`PcmProvider::take_rack` / `put_rack`). `AudioSources::dry()` has none: transcription and silence
  detection hear clips without effects. Scrub grains are dry too.
- A chain knows the time it expects next and starts anew after a jump. Touching clips hand it over.
- Noise reduction and pitch need later sound: the clip chain reads ahead, so nothing is delayed.
- Building a chain may allocate on the feeder; running one never does (`tests/audio_fx_alloc.rs`).
- `normalize_timeline` (`loudness.rs`), `normalize_clip` and `clip_noise` (`clip.rs`) serve the sound jobs
  ([05](05-ipc-contract.md) §4.6f).

## 7. Audio pace and the time stage (0370)

`Voice.pace: AudioPace { speed, reverse, preserve_pitch }` comes from the clip
(`AudioPace::of`; `preserve_pitch` is normalized to true at 1x). Everything below runs on the
feeder or export thread; the callback is unchanged.

| Pace | Path |
|---|---|
| 1x forward | the shared reader pool (section 6), no stage |
| any other | a `PacedVoice` keyed by clip id in `AudioSources`: its own reader (taken from the pool, returned when the clip plays at 1x again), a `TimeStage` if the speed is not 1x, reverse windows if reversed |
| faster than 4x | silent, not read |
| speed curve | a `PacedVoice` with a `CurveStage` instead of the `TimeStage` (section 7.1), always read |

- **`TimeStage`** is a `libavfilter` graph `abuffer -> chain -> aformat -> abuffersink`, stereo
  `f32` at the mix rate. Pitch preserved: `atempo` chained so each factor is within 0.5..=2
  (`n = ceil(|log2 s|)`, two instances at 4x, four at 0.1x). Not preserved:
  `asetrate = rate x percent / 100, aresample = rate` (exact for rates divisible by 100). Source
  PCM is pushed in 512-frame chunks as the output FIFO needs it.
- **Alignment.** `atempo` output is early: output frame `y` carries source frame
  `(y + lead) x speed`, lead 7 to 27 ms for one instance (more for chains: about 175 ms at 0.1x).
  `stage_lead` measures it once per (speed, rate) per process on synthetic bursts (7 to 15 ms of
  CPU, cached). After a reset at source time `x` the voice feeds from
  `preroll = (drop + lead) x speed` source frames before `x` and the stage drops `drop` output
  frames (one 2048-frame window at 48 kHz for `atempo`, hiding its fade-in; 64 for the resampler,
  whose lead is 0). Result: content lands at `start + (x - source_in) / speed` within about
  +-4.5 ms for `atempo` (WSOLA places each 21 ms fragment by correlation; measured worst 4.4 ms at
  4x, 3.7 ms at 2x, 1.2 ms at 0.5x) and within 0.05 ms for the resampler and 1x reverse. No drift:
  10 minutes at 1.5x end within 5.6 ms.
- **Reverse.** Windows of 1 s are decoded forward (one seek each, with the reader's 200 ms
  preroll), reversed in place and handed out downwards; the first frame plays the sample that
  contains `source_time`. Sample-exact across window boundaries at 1x.
- **Continuity.** A read continues the voice when it asks within 2 ms of where the previous read
  ended; a seek, jump, pace change or a drifted stage (backlog outside its bounds by more than
  10 ms) re-anchors it: stage reset (graph rebuilt) and reader seek. At a split point the next
  clip takes over the previous clip's voice when it starts within one sample of its end, so it
  plays without a seek or a new graph. `prefetch` builds, positions and primes the voices of
  paced jump cuts within the lookahead.
- **Cost** (dev build, this laptop, one voice, 48 kHz): `atempo` 0.14 to 0.3 % of one core at 0.5x
  to 2x, 0.5 to 0.9 % at 4x (two instances); resampling under 0.2 %. Budget: 2 % per voice.
- **Export** builds its own `AudioSources` and `MasterBus` and calls the same `mix_block`
  through it; 48 kHz in blocks of
  1024 and 96 kHz in blocks of 256 put the content at the same time (within one 48 kHz sample
  for resampling and reverse, 1.3 ms for `atempo`, whose window scales with the rate).
- **Upgrade path:** `signalsmith-stretch` (MIT) can replace the graph inside `TimeStage`.

### 7.1 Speed curves (0640)

`Voice.curve: Option<CurveVoice>` carries a curved clip's curve, the curve time of the first frame and
the playing position at curve time 0; `pace` is then 1x, forward or reversed. `CurveStage`
(`audio/curve.rs`) pulls the source in playing order (reversed through the same windows, so its input
always ascends) into a fixed buffer. The position of every output frame comes from the clip's integer
map, never from adding steps, so there is no drift and no re-anchoring:

- `preserve_pitch` off: a 32-crossing Kaiser-windowed sinc at the exact position, cutoff `1 / speed`
  above 1x. Clicks land within 0.5 output frame of the map after 1 s and after 10 minutes; tones above
  the new Nyquist limit are 113 dB down; 1x parts are sample-exact.
- `preserve_pitch` on: 40 ms Hann grains every 20 ms, each centred where the map puts it and shifted by
  at most 8 ms to the best normalised correlation, with a cost for the shift (`SHIFT_COST`). Burst
  centres stay within 5 ms (worst measured 4.3), also after 10 minutes; a 110 Hz to 3 kHz sine keeps its
  pitch within 0.05 % and its level within 0.35 dB. On the test song the level of 50 ms pieces stays
  within -2.1..+0.1 dB of the source at up to 3x (`atempo` at 2x: -2.4..+0.2 dB).
- The gain falls from 1 at 3.5x to 0 at 4x of the momentary speed.

A read continues the voice when origin, points, direction, pitch flag and time (within 2 ms) match, so
the halves of a split share one voice and sound bit-identical to the whole clip. Building a stage
allocates; restarting, feeding and taking never do (`tests/audio_master_alloc.rs`). One curved voice with
the pitch kept costs about 1 % of real time with decoding (release). Scrub grains ignore the curve and
are silent where it is faster than 4x.

### 7.2 Compound clips (0640)

A compound clip is a paced voice at every speed (`compound-group-speed-curves.md` §4.7). Its reader,
`NestedReader`, runs the mixer over the timeline inside with an `AudioSources` of its own, so track volume,
mute, fades and pan inside apply first and the compound's own gain, channel mode, speed, curve and reverse
apply to the result. No limiter and no master volume inside. The timeline comes with every
read, because the project may change between blocks. At 1x the sum equals the direct mix to the sample
(`tests/audio_compound.rs`), and mixing does not allocate once the voices exist. The limit of 16 readers holds per
nesting level. Playback, export, loudness and the speech mixdown share this path.

## 8. Skim and source preview (0340)

- **What plays** is a `PlaySource` (`crates/engine/src/playback/source.rs`): the shell's timeline
  snapshot, or for `PlaybackTarget::Media` a **source project** (`source_project`) built from that
  media: one clip of the whole media on one track, canvas = the media's display size (audio-only:
  the timeline canvas, black), the media's own frame rate when the flick grid allows it (else the
  nearest common rate within 1 %, else the timeline's), an image held for 5 s, and audio props
  when the media has sound. The render thread, `Playback` (range, clamps, frame grid), the feeder
  (`mix_block`'s voices: that one clip, which reads the default audio stream) and `NoAudio` all
  read it through `ProjectSource::project`, so source preview needs no second render or audio
  path. It is rebuilt lazily (compare-and-swap) when the timeline snapshot changes; media removed
  from the project keeps its clip without the asset (offline placeholder, silent).
- **Target change** (`Playback::set_target`, `Transport::retarget`): pauses on the frame on screen,
  keeps the timeline playhead when leaving the timeline, switches, then seeks exact (new
  generation, skim cleared) to media time 0 or back to the kept timeline playhead (clamped). A
  project replacement (`Playback::reset`) returns to the timeline. Ticks carry `target`.
- **Skim** (`Playback::set_skim`, `TransportShared::skim`): only while paused; clamped to the range
  of what plays; the paused draw uses it instead of the playhead; no audio command, no generation,
  no tick (`TransportWake::Skim` only redraws). Play (`Transport::start`), a target change and a
  reset clear it; seek and step do not.

## Links

- [playback design](../design/playback.md), [export design](../design/export.md) (mixer reuse)
- [compound-group-speed-curves design](../design/compound-group-speed-curves.md) (task 0640): curves and compound
  sound
- [ADR-0004 — Threading and model ownership](../adr/0004-threading-and-model-ownership.md)
- [07 — Preview and render](07-preview-and-render.md): transport, frame choice, scheduler, ticks
- [05 — IPC contract](05-ipc-contract.md): transport commands and `playback-tick`
