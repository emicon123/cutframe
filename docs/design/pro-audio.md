# Design: pro audio (loudness targets, noise reduction, effects, ducking, mixer)

- **Status:** Implemented (task 0730). A record, not a spec. How the effects *sound* on real
  recordings is still to be judged by ear (§9).
- **Date:** 2026-12-24
- **Features:** F3.13 loudness normalisation, F3.14 noise reduction, F3.15 voice enhancement, F3.16
  ducking, F3.17 voice effects, F3.18 equaliser, F3.19 compressor, F3.22 fade shapes, F3.24 mixer.
  Audited before the work: F3.13 and F3.19 were partial (task 0611: measuring, the master limiter),
  the others did not exist.
- **Builds on:** `audio-basics.md` (gain path, meters), `audio-polish.md` (master stage, loudness
  meter), `speech-tools.md` §4.2 (dry speech mixdown); ADR-0006.
- **No ADR:** no change to threading or to the seam between crates. One new dependency, `rustfft`
  (MIT OR Apache-2.0). Schema v21.

## Decisions

| Topic | Decision | Rejected (why) |
|---|---|---|
| Where effects run | Inside `mix_block`, on the feeder or export thread, so preview = export | Rendering effects to files (stale files, disk, a wait after each slider step) |
| Shape of the chain | A fixed chain per clip and per track, one instance of each effect | A free list of plug-ins (order and duplicates to explain; no need for a voice-led video) |
| Noise reduction | Spectral gain with a noise profile measured from the clip | A neural model (another download, 10 to 50 ms of latency per voice, CPU cost for each voice) |
| Look-ahead | The clip chain reads ahead, nothing is delayed | Delaying every other voice to match (moves the picture against the sound) |
| Pitch | Overlapping grains aligned by correlation | A phase vocoder (smears speech transients) |
| Ducking trigger | Level in the speech band of the other tracks, live in the mixer | Keyframes written once (stale after every cut); a speech detector (music is chosen by track anyway) |
| Normalising | Measure, set one ordinary volume, verify | A hidden gain in the export (preview and export would differ) |
| Mixer | A panel under the timeline toolbar with one row per track | Vertical channel strips (need height the timeline needs) |

## 1. Goal and non-goals

Clean, consistent sound for voice-led videos without leaving the editor. Everything is heard at once
in the preview, sounds the same in the export, and is one undo step.

**Non-goals:** keyframed effect settings, plug-ins (VST), a free effect order, side-chain
compressors, buses and sends, a solo button, a parametric equaliser with a curve editor, vocal
separation (F3.23 is out of scope), saving effect presets of one's own.

## 2. User flow

- **Inspector → Audio effects** (clips with sound): bring the clips to a loudness target; *Reduce
  noise* learns the noise and turns the reduction on at 50 %; voice enhancement; a voice effect with
  its strength; pitch; equaliser and compressor with presets. **Audio** has the shape of both fades.
- **Mixer** (button in the timeline toolbar): per track mute, level, volume, pan, equaliser,
  compressor and ducking; the master volume, limiter and loudness.
- **Loudness** popover: *Normalise* the timeline to −14 (YouTube), −16 or −23 LUFS.

Ducking: set the music track to *Turn down under speech*. Every other track triggers it unless set to
*Ignore*.

## 3. Model

`crates/app-core/src/audio_fx.rs`. All defaults are neutral.

| Field | Meaning and range |
|---|---|
| `AudioProps.fade_in_curve`, `fade_out_curve` | `FadeCurve`: `linear`, `equalPower`, `smooth`, `slow`, `fast`; a fade-out is the mirror image |
| `AudioProps.fx: AudioFx` | the clip's chain |
| `AudioFx.denoise`, `noise_profile` | strength `0..=1` and the noise in 32 bands from 50 Hz to 16 kHz, dBFS per hertz; without a profile nothing happens. Splits and copies keep the profile |
| `AudioFx.pitch` | −12..=12 semitones at constant speed |
| `AudioFx.enhance` | `0..=1` |
| `AudioFx.equalizer` | low cut (0 = off, 20..=400 Hz), shelf at 100 Hz, bells at 300 Hz, 1 kHz, 3.5 kHz, shelf at 10 kHz, each ±15 dB |
| `AudioFx.compressor` | threshold, ratio `1..=20`, attack, release, make-up gain; `None` = off |
| `AudioFx.voice` | `{ kind, amount }`: chipmunk, monster, robot, telephone, echo, reverb |
| `Track.audio: TrackAudio` | the mixer strip: `pan`, `equalizer`, `compressor`, `ducking` |
| `Ducking` | `Trigger` (default), `Ignore`, `Duck { amount, threshold, attack, release }` |

Chipmunk and monster are pitch changes; with `pitch` they add up to at most an octave.

### 3.4 Commands

- `SetClipProperty` gained the keys `fadeInCurve`, `fadeOutCurve`, `denoise`, `pitch`, `enhance`,
  `equalizer`, `compressor`, `voiceEffect`; gestures and reset work as for the other keys.
- `SetTrackAudio` replaces a track's strip; a gesture; works on locked tracks like `SetTrackVolume`.
- `ReduceNoise` stores learned profiles and turns the reduction on; a clip that already has an
  amount keeps it.
- `ScaleClipVolumes` multiplies clip volumes, keyframes included, clamped to the volume range.

### 3.5 Schema

v20 → v21 only bumps the version: neutral values are not written, so a file without effects differs
only in its version. Fixture `project-v21.json`. An older app refuses the file (`projectTooNew`).

## 4. Engine

`crates/engine/src/audio/fx/`. The order for a clip: speed and channel mode → **noise reduction →
pitch → enhancement → equaliser → compressor → voice effect** → volume, fade and pan. For a track:
sum of its clips → **equaliser → compressor → ducking** → volume and pan. Then the master stage.

`mix_block` works in pieces of 1024 frames. When a track is ducked, the other tracks are mixed first:
their sum (without `Ignore` and muted tracks) is the side signal. The state lives in one `FxRack` per
`AudioSources`; the mixer borrows it from its provider (`take_rack` / `put_rack`).
`AudioSources::dry()` has none and serves the speech mixdowns, so effects do not change
transcription or silence detection.

- **State:** a chain notes the time it expects next; any other time (seek, loop) starts it anew.
  Clips that touch hand their state over, so a cut is not heard.
- **Scrubbing** plays clips without effects; only fades, volume and pan apply.
- **Tails** of echo and reverb end with the clip.

### 4.1 No allocation

Building or changing a chain may allocate, like opening a reader; running one does not.
`tests/audio_fx_alloc.rs` counts allocations with every effect, strip and ducking on, over changing
block sizes. The device callback never sees effects at all.

### 4.2 The effects

- **Noise reduction:** a short-time Fourier transform with four-fold overlap; the decision-directed
  gain of Ephraim and Malah (1984), at most 30 dB. Both channels share one transform and one gain.
  The profile is the average spectrum of the quietest 5 % of the clip; a clip with no passage at
  least 6 dB below the rest gives none.
- **Pitch:** 40 ms grains every 20 ms, each moved by up to 10 ms to continue the previous one in phase.
- **Enhancement:** four filters (rumble and mud out, presence and air in) and gentle levelling.
- **Compressor:** linked channels, 6 dB soft knee.
- **Ducking:** the level of the side signal between 200 Hz and 4 kHz against the threshold, held for
  600 ms so that the music does not pump in the pauses of a sentence (these reach half a second).
- **Equaliser:** second-order filters from the RBJ cookbook.

### 4.4 Measuring and normalising

- `normalize_timeline(project, target)` renders the timeline through the master stage, measures it and
  corrects the master volume, at most five times, until it is within 0.3 LU. The later corrections
  make up for what the limiter takes back. The best render wins when the target cannot be reached
  (volume at its top of ×4, limiter saturated). A silent timeline has no answer.
- `normalize_clip` does the same for the volume of one clip, played alone with its effects, without
  fades, track and master volume but through the limiter: without it, a voice with high peaks came
  out 1.2 LU too quiet at −14 LUFS.
- `clip_noise` measures the noise of the clip's sound before its volume and effects.

`tests/export_extras.rs` exports normalised timelines to WAV and checks the loudness of what was
encoded: within 1 LU of −23, −14 and −7 LUFS.

## 5. Jobs

`src-tauri/src/sound_jobs.rs`: normalise the timeline, normalise clips, learn noise. One at a time
(`busy`), cancellable, cancelled when the project is replaced or the app quits. The edit is one undo
step made once no gesture is open; clips deleted or locked meanwhile are left out.
`sound-job-report { jobId, changed, skipped, limited, integrated? }` comes just before
`job-finished`: `skipped` had nothing to measure, `limited` stopped at the top of the volume range.

## 6. UI

### 6.1 Audio effects section

`features/inspector/AudioEffectsSection.tsx`. Several clips edit together; different values show as
"Mixed". `features/audio/audioFx.ts` holds pure helpers (the presets come from
`app_core::audio_fx` through `bindings.ts`), `fxFields.tsx` the fields
shared with the mixer, `soundJobs.ts` the running job and the toast with its result.

### 6.2 Mixer

`features/audio/MixerPanel.tsx`, one row per video and audio track and the master. Its popovers
hide the native preview while open. Levels go straight to the DOM as in the headers.

## 7. Limits

- Effect settings are not keyframed.
- The profile is stationary: noise that changes (a passing car) stays.
- Its 32 bands average a single narrow tone away: a 6 kHz whine drops only 5 dB at 100 %. Hum at the
  low end, where bands are narrow, drops well.
- Two effects of the voice list at once are not possible.
- Beat, silence and speech detection hear the clips without effects.

## 8. Tests

- **app-core:** ranges, commands, gestures and undo, reset, migration and round trip of the fixture.
- **engine:** each effect on synthetic signals; chunk size does not change the result; seams between
  clips; ducking; no allocation; normalising, also into the limiter; export within 1 LU.
- **src-tauri:** the jobs end to end with real files, `busy`, cancel, locked and deleted clips.
- **Vitest:** section, mixer, helpers, job store. **E2E:** `23-pro-audio`.

## 9. Checked on the PC (2026-12-25)

In the app, with synthesised Polish and English speech over noise and hum, measured in the exported
files: pauses 14 dB quieter at 50 % noise reduction and 21 dB at 100 %, speech unchanged within 1 dB;
ducking by exactly the set amount; no clipping or shift from any effect; four tracks with effects
played for 20 s without an underrun. Fixed after these measurements: normalising single clips behind
the limiter, enhancement that got quieter at 50 %, ducking that let the music rise inside a sentence.

Nobody has listened to it yet. Still to judge by ear, with real recordings: noise reduction on a phone clip
(warbling, dull consonants), enhancement at 100 %, each voice effect, music under speech with the
default ducking times, and playback without drop-outs with effects on several tracks.
