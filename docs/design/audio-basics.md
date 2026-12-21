# Design: audio basics: track and master volume, pan, meters, fade handles, volume keyframes on the line, extract audio, voiceover recording, beat markers

- **Status:** Implemented (task 0610). This file is a record, not a spec. Follow-up: the user's
  answers to the open questions (2026-12-21) are below and are designed in `audio-polish.md`
  (task 0611).
- **Date:** 2026-12-20
- **Features:** F2.76 (music on audio tracks), F2.77 (extract audio), F2.78 (voiceover
  recording), F2.79 (fade handles), F2.80 (volume rubber band with keyframes), F2.81 (track and
  master volume), F2.82 (level meters), F2.83 (pan, mono/stereo), F2.84 (speed with pitch
  options), F2.85 (beat markers).
- **Builds on:** `playback.md` (§5 clock, §6 audio path), `clip-speed-audio.md` (§3.4
  `SetClipProperty`, §5.3 voices), `effects.md` (§4.3 keyframes, §4.4 keyframed properties),
  `timeline-editing.md` (§3.3 tracks, §4.15 track flags, §6.2 snapping), `media-import.md` (§6.2
  import job), `export.md` §4.5, `preferences.md`, `platform-integration.md`, ADR-0002 (schema
  versions), ADR-0003 (IPC), ADR-0004 (threading), ADR-0006 (gestures), ADR-0010 (macOS).
- **ADR:** none. Nothing here changes a `CLAUDE.md` rule: the output callback is untouched, the
  new input callback follows rule 4 (no allocation, lock, I/O or logging), preview and export keep
  sharing `mix_block`, time stays integer flicks, the only new dependency (`hound`, Apache-2.0,
  pure Rust, a WAV writer) is not a core-area one, and FFmpeg stays the LGPL build.

## Audit (2026-12-20)

| ID | Before this task | Scope here |
|---|---|---|
| F2.76 Music on audio tracks | **Done.** Audio files import (`importMedia`), `Placement::Append` puts audio-only media on the first unlocked audio track (a new one if there is none), `mix_block` plays and exports them | Nothing. Mark `done` in the catalog |
| F2.77 Extract audio | Missing. `detachAudio` (F1.x) exists for timeline clips but makes no file | New job (§5.4) |
| F2.78 Voiceover recording | Missing. `cpal` is used for output only | New recorder (§5.5) |
| F2.79 Fade handles | Partial: `AudioProps.fade_in/fade_out` with clamping and the inspector's two sliders exist (0370); nothing on the timeline | UI only (§6.1) |
| F2.80 Volume rubber band with keyframes | Partial: the line drags the static volume; keyframed volume is drawn dimmed at its static value and cannot be dragged. The backend has keyframed volume (0520: `toggleKeyframe`, `moveKeyframes`, `removeKeyframes`, sample-accurate keyframes in the mixer), and the selected clip's keyframe diamonds already move volume keyframes in time together with every other property of that clip | Draw the real curve, add/remove/drag points (§6.2); one new command for a 2-D point drag (§3.4) |
| F2.81 Track and master volume | Missing: `Track` has `muted`, `hidden`, `locked` only | Model, migration, commands, mixer (§3, §5.1) |
| F2.82 Level meters | Missing | Feeder-side levels read against the clock (§5.2); event `audio-levels` |
| F2.83 Pan / balance; mono/stereo | Pan missing. Mono sources **already** play centred on both channels at full level (`reader.rs`: mono is resampled as mono and duplicated); multichannel sources are downmixed to stereo by `swresample`; export is always stereo | Clip pan only (§3.1, §5.1) |
| F2.84 Speed with pitch options | **Done** by 0370 (F1.79, F1.80): speed 0.1×–100×, *Preserve pitch* toggle (`atempo` or `asetrate`), voices above 4× silent in preview and export | Nothing. Pitch shift without a speed change is a non-goal |
| F2.85 Beat markers | Clip markers (F2.89) exist (`addMarker` with `{ kind: "clip" }`), but only from the markers panel, and clip markers are **not** snap targets (`editDrag.ts` snaps to 0, the playhead, timeline markers and clip edges) | A tap shortcut and clip markers as snap targets (§6.6), UI only |

## Decisions

| Topic | Decision | Rejected (why) |
|---|---|---|
| Where gains live | `Track.volume` (0..=4, not animatable), `Project.master_volume` (0..=4, not animatable), `AudioProps.pan` (-1..=1, not animatable). All three are model data, so export hears them and undo covers them | A separate mixer object in the project (one more structure for three numbers); keyframed track volume (automation lanes are pro post-production) |
| Pan: clip or track | **Clip** pan (`AudioProps.pan`), edited in the inspector through `setClipProperty`. It moves with detach audio, copy/paste attributes and reset | Track pan (a second control per track header for a rare edit; a hobby video pans a single sound effect, not a whole track); both (two places to look for one effect) |
| Pan law | Balance with an equal-power curve, **normalised to unity at centre and never above unity**: `θ = (pan + 1) π/4`, `gL = min(1, √2 cos θ)`, `gR = min(1, √2 sin θ)`. The near side stays at 1, the far side follows the sine curve to 0 | Plain equal-power (`cos θ, sin θ`): −3 dB at centre changes every existing project's loudness; centre-unity equal power (`√2 cos θ`) without the cap: +3 dB on one side clips a loud stereo source; linear balance: a dip in perceived loudness in the middle of a sweep |
| Mono/stereo | Unchanged: mono sources play on both channels at full level, multichannel is downmixed to stereo, export is stereo. Recording is mono (§5.5) | A per-clip "left only / right only / mono" channel mode (open question 3: a real fix for a camera whose mic is on one channel, but not asked for yet) |
| Gain order | voice PCM × (clip volume × fade) × pan × track volume → sum → × master volume → meter → clamp to −1..=1 | Master before the meter (the meter would not show what clips) |
| Meters: where computed | In `mix_block`, which returns per-track and master **peaks** for the block. A track's clips never overlap, so its peak is the maximum of its voices' post-gain peaks: exact, no per-track buffer | A per-track scratch buffer (stack size depends on block length); RMS/LUFS (peak is what tells a hobbyist about clipping; loudness is open question 4) |
| Meters: getting them to play time | The feeder pushes one `LevelFrame` per mixed block (tagged session, seek generation, epoch, time) into a second wait-free `rtrb` ring; the IPC side folds the frames that the **clock** says are audible now and drops stale ones. The output callback is not touched | Atomics written by the output callback when a block plays (exact, but the callback would need track ids or slot generations in `AudioBlock`, which is copied 188 times a second and would grow by ~640 bytes; rule 4 code would change for a display feature); showing the feeder's levels directly (85–340 ms early) |
| Meters: transport | Event `audio-levels` at most 30 Hz while playing at 1×, plus one all-zero event when playback stops. The UI does peak hold and fall-off | Polling a command (30 IPC round trips a second for data Rust already pushes); 60 Hz (no visible gain) |
| Track volume on locked tracks | Allowed, like mute: it is a mix control, not an edit of the track's clips | Failing with `TrackLocked` (the user locks a track to protect clip positions, not its level) |
| Fade handles | Pure UI over the existing `setClipProperty(fadeIn / fadeOut)` gesture | A new command (the property, clamping and undo already exist) |
| Rubber band points | Ctrl/Cmd+click on the line toggles a point (`toggleKeyframe`), right-click a point → **Delete point** (`removeKeyframes`), dragging a point moves it in time **and** value as **one** gesture with a new `setVolumeKeyframe` command | Axis-locked drags with the existing `moveKeyframes` + `setClipProperty(at)` (one gesture cannot run two commands, and diagonal drags are the natural rubber-band move); a click on the line adding a point (a plain drag already moves the static line) |
| Extract audio: how | Decode the media's first audio stream with the same `AudioReader` playback uses (so timing, `origin` and edit lists match what the editor plays) and write **16-bit PCM WAV, stereo, at the stream's rate** with `hound` | Stream copy (a container per codec, AAC priming and edit lists shift timing against the video by 20–45 ms, odd codecs); AAC re-encode (a generation loss for a file that only feeds the editor); FFmpeg's WAV muxer (writes its sizes only at the end, see recording) |
| Recording format | **Mono 32-bit float WAV** at the input device's rate (`hound`), the header's sizes rewritten every second so a crash leaves a playable file | 16-bit (the device delivers `f32`; no conversion, no clipping of a hot input in the file); stereo (a mic on input 1 of a two-channel interface would play on the left only) |
| Where generated files go | **Next to the project** in `<project folder>/<project file stem> audio/` when the project has a file; `<user Music folder>/Cutframe/` (Windows `FOLDERID_Music`, macOS `~/Music`, Tauri `audio_dir()`) for a project never saved, or when the project folder is not writable. Names: `<source stem> audio.wav`, `Voiceover <YYYY-MM-DD HH-MM-SS>.wav`, then ` (2)`, ` (3)` on collision. Never the cache folder (the user can clear it) | App data (hidden; a user who moves the project cannot find the files); always the Music folder (not next to the project, so a copied project folder loses its voiceovers); a new preference (YAGNI, open question 2) |
| Recording sync | The input callback stamps each chunk with its capture time on the same monotonic clock the output clock uses; at the first clock reading of the recording's play session the recorder pairs "timeline time `T1` audible at nanos `N1`". The clip starts at the playhead, `source_in` = time between the file's first sample and the audible start of playback (§5.5.4). A latency correction preference covers devices that misreport latency | Aligning by the command's arrival time (off by preroll, 100–300 ms); cross-correlating the recording with the timeline mix (fails on a voiceover, which is not in the mix); drift correction between input and output clocks (≤ 30 ms over 10 minutes, open question 5) |
| Recorder UI | A **Voiceover panel** that replaces the inspector column while open: device picker, input channel, level meter, countdown, Record / Stop / Discard. Not a modal: the user must watch the native preview while recording, and the DOM may not draw over it (ADR-0005) | A modal dialog (it would hide the preview through `usePreviewOccluder`); a countdown over the preview (the engine would have to draw it) |
| Countdown | 3 s in the panel (big digits), then the backend starts recording and playback together. Off switch in the panel, remembered in preferences | A countdown in the engine (no need: sync comes from the clocks, not from when the command arrives) |
| Takes | Every take goes on a **new audio track** named "Voiceover N" just below the main track, as one undo step (asset + track + clip) | Reusing a free voiceover track (more rules; the user deletes bad takes); punch-in recording (pro) |
| Beat markers | A **clip marker** in a beat colour on the audio clip under the playhead, added with **B** (also while playing). One `addMarker` per tap. Clip markers become snap targets | A new marker kind (a beat is just a marker); automatic beat detection (F3.x, not asked); a "beat session" grouping taps into one undo step (open question 6) |

## 1. Goal and non-goals

Afterwards the user sets each track's volume and the master volume, sees per-track and master
level meters while playing, pans a clip left or right, drags fade handles on the corners of a clip,
shapes the volume over time on the clip's line by adding, dragging and deleting points, extracts the
sound of a video into the media panel as its own file, records a voiceover from a chosen microphone
with a level meter and a countdown while the timeline plays (it lands in sync on a new audio
track), and taps **B** to the music to put beat markers on the music clip, which clips then snap
to. Export sounds exactly like the preview in all of this.

**Non-goals** (hobby scope, `CLAUDE.md`): automation lanes and keyframed track volume, track pan,
buses/sends/groups, a limiter or compressor on the master (open question 4), loudness
normalisation and LUFS meters, input monitoring through the headphones, punch-in and loop
recording, drift correction between input and output clocks, multi-input recording, automatic beat
detection, audio pitch shift without a speed change (F2.84 is done), stream copy of extracted
audio, per-clip channel modes (open question 3), and the MCP connector's tools for the new commands
(tasks 0990+).

## 2. User flow

| Action | Input | Result | History |
|---|---|---|---|
| Track volume | Track header: click the volume value next to the mute icon → popover slider 0–400 % (detent 100 %), number field, dB readout. Double-click the value resets to 100 % | `setTrackVolume` gesture | one entry per drag or typed value |
| Master volume | Master strip at the right edge of the timeline: same popover from the **Master** label | `setMasterVolume` gesture | one entry per drag |
| Meters | Thin horizontal bar at the bottom of each track header (tracks with sound); stereo vertical meter in the master strip; red clip light above 0 dBFS (click to reset). Peak hold 1 s, fall-off 24 dB/s | `audio-levels` | none |
| Pan | Inspector → Audio: **Pan** slider L100 … C … R100 (detent at centre), double-click resets | `setClipProperty(pan)` on every selected clip with sound | one entry per drag |
| Fade in / out | Drag the small square handle at the top-left / top-right corner of a clip with sound inward; readout "Fade in 1.2 s". Snaps to project frames; Shift disables snapping | `setClipProperty(fadeIn / fadeOut)` gesture on that one clip | one entry per drag |
| Volume line, static | Drag the line up/down (exists), Shift = fine | `setClipProperty(volume)` | one entry per drag |
| Add / remove a point | Ctrl+click (Cmd+click on macOS) on the line | `toggleKeyframe([{clip, volume}], at)` | one entry |
| Move a point | Drag a point: time and value together; Shift = fine value, Alt = no time snapping | `setVolumeKeyframe` gesture | one entry per drag |
| Delete a point | Right-click a point → **Delete point** | `removeKeyframes` | one entry |
| Extract audio | Media panel: right-click a video item with sound → **Extract audio** (several selected: each) | job; a WAV per item appears in the media panel | one entry for the job |
| Voiceover | Timeline toolbar: microphone button, or **Edit → Record voiceover…** → Voiceover panel opens with the input meter running. **Record** (or **R** while the panel has focus) → countdown 3-2-1 → recording + playback from the playhead. **Stop** (button, Space or Escape) → the take lands on a new track at the playhead. **Discard** throws the take away | `openRecorder`, `startRecording`, `stopRecording` / `discardRecording`, `closeRecorder` | one entry per kept take |
| Beat marker | **B** (paused or playing): a beat marker on the audio clip under the playhead | `addMarker({ kind: "clip", clip }, offset, "", BEAT_COLOR)` | one entry per tap |

Rules:

- Slider and handle drags are ADR-0006 gestures: `update` per animation frame, `commit` on
  pointer-up, Escape or lost capture → `cancelGesture`. Undo during a drag cancels it.
- Fade handles, line points and pan are disabled on locked tracks (the commands fail with
  `trackLocked`). Track volume works on locked tracks.
- While recording, the timeline, inspector, menus and shortcuts other than Stop/Escape/Space are
  disabled (the UI's `recording` flag); the preview keeps playing.
- **B** picks the clip in this order: a selected clip with sound under the playhead; else the
  topmost clip on an **audio track** under the playhead; else the main-track clip with sound under
  the playhead; else nothing happens and a toast says "No audio clip under the playhead". Clips on
  locked tracks are skipped.
- New shortcuts go into the shortcut registry (`actions.ts`), inactive while a text field has
  focus: **B** (beat marker). **R** only inside the Voiceover panel.

## 3. Model changes (`app-core`)

### 3.1 Types

```rust
// crates/app-core/src/model.rs
pub struct Track {
    pub id: TrackId,
    pub kind: TrackKind,
    pub name: String,
    pub muted: bool,
    pub hidden: bool,
    pub locked: bool,
    /// NEW (F2.81). Linear gain applied to every voice of the track, 0..=4 (+12 dB); 1 =
    /// unchanged. Not animatable. Meaningful on tracks that can sound (audio tracks and video
    /// tracks with media clips); kept but ignored on text, caption and adjustment tracks.
    #[serde(default = "unity")]                // written always
    pub volume: f32,
    pub clips: Vec<Clip>,
}

pub struct Project {
    // ...
    /// NEW (F2.81). Linear gain of the mix before the final clamp, 0..=4. Not animatable.
    #[serde(default = "unity")]                // written always
    pub master_volume: f32,
}

// crates/app-core/src/props.rs
pub struct AudioProps {
    pub volume: Animated<f32>,
    pub fade_in: Time,
    pub fade_out: Time,
    pub preserve_pitch: bool,
    /// NEW (F2.83). Balance, -1 (left) ..= 1 (right), 0 = centre. Not animatable.
    #[serde(default)]                          // written always
    pub pan: f32,
}

/// The track and master volume range (the clip volume range, `MAX_VOLUME`, reused).
pub const MAX_TRACK_VOLUME: f32 = 4.0;
```

`AudioProps::pan_gains(&self) -> (f32, f32)` implements the law of the Decisions table; it lives
in `app-core` so the mixer and tests share it. `AudioProps::default()` has `pan: 0.0`;
`ResetClipProperties` resets it (key `pan`); `DetachAudio` and attribute copy/paste carry it with
the rest of `AudioProps`.

### 3.2 Invariants (added to `validate.rs`)

- `Track.volume` and `Project.master_volume` are finite and in `0..=4`.
- `AudioProps.pan` is finite and in `-1..=1` (`AudioProps::check`).
- A file that breaks them does not load (`InvalidProject`), as for every other range.

### 3.3 `PropertyValue` / `PropertyKey`

```rust
pub enum PropertyValue {
    // ...
    /// -1..=1; values outside are rejected (not clamped). Not animatable: `at` is ignored.
    Pan(f32),
}
pub enum PropertyKey { /* ... */ Pan }
```

`SetClipProperty` applies `Pan` to every listed clip with `audio` (clips without are skipped, as
for `Volume`); `changes()` is false when every clip already has the value.

### 3.4 Commands (in `crates/app-core/src/command/`, one history entry each)

| Command | File | Behaviour | Label |
|---|---|---|---|
| `SetTrackVolume { track, volume }` | `tracks.rs` | Sets `Track.volume`. Rejects non-finite or out-of-range values (`InvalidValue`), unknown tracks (`TrackNotFound`). **Locked tracks allowed.** `changes()` for no-op skipping | `SetTrackVolume` |
| `SetMasterVolume { volume }` | `tracks.rs` | Sets `Project.master_volume`; same checks | `SetMasterVolume` |
| `SetVolumeKeyframe { clip, key, time, value }` | `keyframes.rs` | Moves the volume keyframe at clip-local `key` to clip-local `time` and sets its value to `value`, keeping its easing. `time` is rounded to the nearest project frame **of the timeline** (`clip.start + time` on the frame grid, as `moveKeyframes` rounds) and clamped into `0..=clip.duration`; `value` must be finite in `0..=4`. Fails with `TrackLocked`, `ClipNotFound`, `KeyframeNotFound` (no volume keyframe at `key`), `InvalidValue`, and `KeyframeCollision` when another volume keyframe sits at the rounded `time`. The list stays sorted | `MoveKeyframes` (existing label: the user sees "Move keyframe") |
| `AddVoiceover { asset, start, source_in, track_name }` | `clips.rs` | One command, so it is one entry and redo restores the same ids: adds `asset` (kind `Audio`) to `media`, inserts a new audio track named `track_name` at the **top of the audio section** (just below the main track), and adds one clip with default `AudioProps` from `start` for `media duration − source_in`, `source_in` as given. `start >= 0`, `0 <= source_in < duration` (the caller normalises, §5.5.4). Fails with `InvalidValue` (not an audio asset, bad times), `DuplicateMedia` (id or content already present) | `RecordVoiceover` |

Extract audio adds its assets with the existing `AddMedia`, wrapped in a `Batch` whose label is the
new `ExtractAudio` (so the history shows "Extract audio", not "Import media").

Every gesture command is applied to `doc.committed()` on each `update`, as `SetClipProperty` is
(ADR-0006): the value sent is absolute, never a delta.

New `HistoryLabel` keys: `setTrackVolume`, `setMasterVolume`, `recordVoiceover`,
`extractAudio`. Each gets an English and a Polish label in `ui/src/i18n/{en,pl}.ts`.

## 4. IPC changes (`src-tauri`)

Commands (all `#[tauri::command] #[specta::specta]`, camelCase in TS; times are flicks checked by
`ipc_time`):

```rust
/// Track volume (F2.81), an ADR-0006 gesture. 0..=4. Works on locked tracks.
/// Errors: `invalidEdit` (unknown track, value out of range or not finite).
pub fn set_track_volume(app, state, track: TrackId, volume: f32, phase: EditPhase)
    -> Result<(), IpcError>;

/// Master volume (F2.81), a gesture. 0..=4. Errors: `invalidEdit` (out of range).
pub fn set_master_volume(app, state, volume: f32, phase: EditPhase) -> Result<(), IpcError>;

/// Drags one volume keyframe of `clip` (F2.80): from clip-local `key` to clip-local `time`
/// (rounded to a project frame of the timeline, clamped into the clip) with `value` (0..=4). A
/// gesture. Errors: `trackLocked`, `invalidEdit` (unknown clip or keyframe, value out of range, a
/// keyframe already at the rounded time). A failed `update` keeps the last valid state.
pub fn set_volume_keyframe(app, state, clip: ClipId, key: Time, time: Time, value: f32,
    phase: EditPhase) -> Result<(), IpcError>;

/// Writes the sound of each video item to a WAV file (§5.4) and adds the files to the media
/// panel as one undo step ("Extract audio"). `media-job-report` (one entry per item, in order,
/// `path` = the new file) comes before `job-finished`. Cancel deletes the files written so far
/// and adds nothing. Errors (before the job starts): `invalidEdit` (empty list, unknown media,
/// media without an audio stream).
pub fn extract_audio(state, media: Vec<MediaId>) -> Result<JobId, IpcError>;

/// The input devices (F2.78), default first. Errors: `unavailable` (the audio system failed).
pub async fn list_audio_inputs(state) -> Result<Vec<AudioInput>, IpcError>;

/// Opens `input` (`None` = the system default) for the Voiceover panel and starts
/// `recorder-status` events. Calling it again switches the device or channel (an active take
/// is discarded first). Errors: `unavailable` (no such device, no input device, it failed to
/// open), `microphoneBlocked` (the OS denied access: Windows privacy setting).
pub async fn open_recorder(state, input: Option<String>, channel: InputChannel)
    -> Result<RecorderInfo, IpcError>;

/// Closes the recorder (discarding an active take). Idempotent.
pub fn close_recorder(state) -> Result<(), IpcError>;

/// Starts a take: writing begins now, the transport pauses if playing and plays from the
/// playhead (loop ignored for this run); `timeline_sound: false` mutes the output for the take.
/// Errors: `unavailable` (no recorder open), `busy` (already recording), `io` (cannot create
/// the file).
pub fn start_recording(app, state, timeline_sound: bool) -> Result<(), IpcError>;

/// Ends the take: pauses playback, closes the file, and starts a job that probes it and adds it
/// with `AddVoiceover` (stage `probing`). The recorder keeps monitoring. Errors: `unavailable`
/// (not recording).
pub fn stop_recording(app, state) -> Result<JobId, IpcError>;

/// Ends the take, pauses playback and deletes its file; nothing is added. Errors: `unavailable`
/// (not recording).
pub fn discard_recording(app, state) -> Result<(), IpcError>;
```

Changed:

- `set_clip_property`: `PropertyValue` gains `{ property: "pan", value: number }`;
  `ClipPropertyKey` gains `"pan"` (reset). `AudioProps` in `ClipView` gains `pan: number`.
- `TrackView` gains `volume: number`; `ProjectView` gains `masterVolume: number`.
- `IpcError` gains `MicrophoneBlocked(String)` (kind `microphoneBlocked`).
- `HistoryLabel` gains the four keys of §3.4.
- `JobStage::ExtractingAudio` is reused for extract audio (doc widened: "writing a media item's or
  the timeline's sound"); progress is samples written / samples.
- `Preferences` (version bump, `preferences.md`) gains:
  `recordingInput: string | null` (device id), `recordingChannel: InputChannel`,
  `recordingCountdown: boolean` (default true), `recordingTimelineSound: boolean` (default true),
  `recordingLatency: Time` (flicks, −0.2 s ..= 0.5 s, default 0; positive moves takes earlier).
  Set with the existing `setPreferences`.

Types:

```rust
pub struct AudioInput { pub id: String, pub name: String, pub is_default: bool, pub channels: u16 }
/// Which input channel becomes the mono recording.
pub enum InputChannel { Mix, First, Second }            // "mix" | "first" | "second"
pub struct RecorderInfo { pub input: String, pub name: String, pub sample_rate: u32, pub channels: u16 }
pub enum RecorderState { Monitoring, Recording, Closed }
pub enum RecorderProblem { DeviceLost, WriteFailed, DroppedAudio }
pub struct StereoLevel { pub left: f32, pub right: f32 }
pub struct TrackLevel { pub track: TrackId, pub peak: f32 }
```

`AudioInput.id` is cpal's `DeviceId` in its `Display` form (stable across runs, `FromStr` back,
`Host::device_by_id`, cpal 0.18); `name` is the device description for display (OS text, not
translated).

Events:

```rust
/// Peaks of what was audible since the previous event (F2.82), linear (1.0 = 0 dBFS; above 1 the
/// master clips). Master is after the master volume, before the clamp. A track is listed when one
/// of its voices played in the window; unlisted tracks are silent. At most 30 Hz while playing at
/// 1x; once with zeros and no tracks when playback stops. Never while paused, scrubbing or
/// shuttling.
#[derive(Event)] pub struct AudioLevels { pub master: StereoLevel, pub tracks: Vec<TrackLevel> }

/// The Voiceover panel's state (F2.78). At most 30 Hz while the recorder is open, and once on
/// every state change. `peak`: input peak since the previous event (linear, mono). `recorded`:
/// length of the take so far (0 while monitoring). `problem` is sticky until the next take or
/// `openRecorder`. `Closed` is sent once when the recorder closes (also after a lost device).
#[derive(Event)] pub struct RecorderStatus {
    pub state: RecorderState, pub peak: f32, pub recorded: Time, pub problem: Option<RecorderProblem>,
}
```

Kebab-case names: `audio-levels`, `recorder-status` (ADR-0003). Payloads are small (≤ 1 KB at
32 tracks).

## 5. Engine impact

### 5.1 Mixer (`audio/mix.rs`, preview and export)

```rust
/// Peaks of one mixed block. Fixed size: `mix_block` stays allocation-free.
#[derive(Clone, Copy)]
pub struct MixLevels {
    pub master: [f32; 2],
    pub tracks: [(TrackId, f32); MAX_METERED_TRACKS],   // first `count` used
    pub count: u8,
}
pub const MAX_METERED_TRACKS: usize = 32;               // tracks past the 32nd sounding one are not metered

pub fn mix_block(project, start, frames, sample_rate, sources, out,
    levels: Option<&mut MixLevels>);                    // NEW last parameter; export passes None
```

- Per voice: the existing `Gain::apply` ramps `volume × fade`; the per-voice constant factor
  `track.volume` and the pan gains `(gL, gR)` multiply the left and right sample inside the same
  loop (two more multiplies, no new pass). A track with `volume == 0` is skipped like a muted one
  (not even read).
- When `levels` is given, `apply` also tracks the voice's post-gain `max |L|, max |R|`; the track's
  peak is `max(L, R)` over its voices (a track's clips never overlap, so this is the peak of the
  track's sum).
- After the sum: `× master_volume`, then the master peaks (pre-clamp), then the existing clamp.
- Scrub grains (`mix_scrub`) apply track volume, pan and master too (what you scrub is what you
  hear) but report no levels.
- **Export parity:** export, audio-only export and the transcription mixdown call the same
  `mix_block`, so they get track volume, master volume and pan without further changes
  (transcription ignores levels).

### 5.2 Meters (`audio/feeder.rs`, `audio/levels.rs`)

```rust
#[derive(Clone, Copy)]
pub struct LevelFrame { session: u32, seek_gen: u32, epoch: u32, time: Time, levels: MixLevels }

impl AudioEngine {
    /// Folds the level frames that are audible by now (by the clock: same session and seek
    /// generation, an older epoch, or the same epoch and `time <= reading.time`) into one
    /// `MixLevels`, dropping stale ones. `None` when nothing became audible. Call it from one
    /// thread at a time (the consumer sits behind a `Mutex` on the non-real-time side).
    pub fn take_levels(&self) -> Option<MixLevels>;
}
```

- The feeder mixes each 1× block with `Some(&mut levels)` and pushes a `LevelFrame` into a
  second `rtrb` ring of 128 frames (≈ 680 ms at 48 kHz, twice the output ring). A full ring
  drops the new frame (the feeder never waits). Silent blocks at other rates push nothing.
- `src-tauri/src/preview/mod.rs`: the tick reporter (`report_ticks`, render thread, ≤ 60 Hz
  while playing) calls `take_levels` and emits `audio-levels` when ≥ 33 ms passed since the last
  one; on the tick that reports the stop it emits the zero event. `TrackId`s are already in the
  frames, so a track reorder or delete during playback needs nothing.
- The output callback, `AudioBlock` and the clock are unchanged.

### 5.3 Fades and rubber band

No engine change: fades and keyframed volume already play sample-accurately (`Gain::apply`).
`SetVolumeKeyframe` changes only model data.

### 5.4 Extract audio (`src-tauri/src/extract_audio.rs`, `engine::audio::wav`)

1. Validate on the main thread (unknown media, no audio → `invalidEdit`); snapshot the assets;
   resolve the target folder (§5.6).
2. On the job pool, per item: open an `AudioReader` on the first audio stream at the stream's
   sample rate, read from media time 0 to the media duration in 1024-frame chunks, convert to
   `i16` and write with `engine::audio::wav::WavWriter` (`hound`, 16-bit stereo). File sample 0
   is media time 0, so the extracted clip lines up 1:1 with the source video at the same
   `source_in`. Progress = samples written / total, `job-progress` at ≤ 10 Hz. Cancel between
   chunks deletes the files written so far.
3. Fingerprint and probe each file with the import code (`import::probe_file`), then one
   `edit_when_idle` with `Batch(ExtractAudio, [AddMedia(assets)])`. A file whose content is
   already in the project (an earlier extraction) is reported `alreadyImported` and deleted.
4. `media-job-report`, then `job-finished`. Previews (waveform) start for the new media as after
   an import.

### 5.5 Voiceover recording (`engine::audio::record`, `src-tauri/src/recorder.rs`)

#### 5.5.1 Threads

```mermaid
flowchart LR
  subgraph RT[cpal input thread - real time]
    CB[InputCallback: downmix to mono, chunk, stamp capture time, push]
  end
  subgraph W[audio-recorder thread]
    ST[owns cpal input Stream]
    WR[pop chunks: peak, WAV writer, header patch 1 s]
  end
  CB -- rtrb ring of InputChunk --> WR
  WR -- RecorderEvent sink --> IPC[src-tauri: recorder-status, 30 Hz]
  CMD[IPC commands on main thread] -- crossbeam msgs --> W
  W -- first clock reading --> CLK[(AudioEngine clock)]
```

- **`audio-recorder` thread** (one, while the panel is open): creates and drops the cpal input
  `Stream` (not `Send`), pops the chunk ring every ≤ 5 ms, computes the input peak, writes the
  file while recording, emits status through a sink. It may allocate, lock and do I/O.
- **Input callback** (`InputCallback::process`, cpal's thread, real time): for each device
  buffer, `capture_nanos = monotonic_nanos() − (callback − capture)` (the output callback's
  method mirrored, same `monotonic_nanos`), then splits the buffer into `InputChunk`s, reduces
  each frame to mono by `InputChannel` (`Mix` = average of the first two channels; `First`,
  `Second`), and pushes them. A full ring counts the lost frames in a plain field and stores
  them in the next chunk that fits (`dropped_before`), so the writer can insert silence and
  keep sync. **No allocation, lock, I/O or logging**; the state is the producer, the channel
  mode, counters; a test runs it under the counting allocator
  (`tests/audio_input_callback_alloc.rs`, like the output's).

```rust
#[derive(Clone, Copy)]
pub struct InputChunk {
    pub capture_nanos: u64,   // monotonic capture time of samples[0]
    pub frames: u16,          // <= INPUT_CHUNK_FRAMES (512)
    pub dropped_before: u32,  // frames lost to a full ring just before this chunk
    pub samples: [f32; INPUT_CHUNK_FRAMES],
}
// Ring: 1024 chunks (≈ 11 s at 48 kHz): the writer can stall on disk for seconds.
```

#### 5.5.2 Device

- `list_inputs()`: the default host's `input_devices()`, each with `id()`, `description()` and
  `default_input_config()`'s channel count; the default device first. On Windows that is WASAPI
  shared mode; the stream uses the device's default config (its mix format, usually 48 kHz
  `f32`); `i16`/`i32`/`u16` formats convert to `f32` in the callback.
- Windows privacy setting off ("Let desktop apps access your microphone"): the stream fails with
  access denied → `microphoneBlocked`; the panel says where to turn it on.
- **macOS** (`cfg(target_os = "macos")`, ADR-0010): the bundle **must** carry
  `NSMicrophoneUsageDescription` in `Info.plist` (Tauri 2 merges `src-tauri/Info.plist` into the
  bundle's), or macOS terminates the app on the first input access. Ad-hoc signed and not
  hardened, so no entitlement is needed; macOS asks once, and may ask again after an update (the
  ad-hoc signature changes). A denial gives silence, not an error: the panel's "no signal for
  3 s" hint covers it (it names System Settings → Privacy & Security → Microphone on macOS).
- Error callback (device removed): status `problem: deviceLost`; an active take is finished and
  kept as if Stop was pressed (nothing is lost), then the state goes `Closed`.

#### 5.5.3 A take

1. `start_recording`: the recorder notes `start_nanos = monotonic_nanos()` and creates the file
   under its final name (§5.6) with a valid header (no `.part` rename: the header is kept valid
   instead); the writer begins with the chunk that contains `start_nanos` (samples before it are
   skipped), so `c0` = capture time of file sample 0. Then the controller pauses the transport if
   playing and plays from the playhead `p` with looping off for this run; with
   `timeline_sound: false` the feeder's output gain is 0 for this play session (a transient
   flag in `AudioEngine`, not model data).
2. While recording, the writer polls `clock.now()` until the first reading of the new session
   and stores `(T1, N1)` = (its timeline time, `monotonic_nanos()` at the read). A `WallClock`
   (no output device) works the same way.
3. Every second the writer flushes `hound` (which rewrites the RIFF sizes). `recorded` in
   `recorder-status` = samples written.
4. `stop_recording`: pause the transport, finish the file, compute the placement (§5.5.4) and
   start a job: probe the WAV, then `edit_when_idle(AddVoiceover)` with track name
   `"Voiceover N"` (N = 1 + the number of tracks already named so; the name is model data, like
   the default track names).
5. `discard_recording`: pause, close and delete the file.

#### 5.5.4 Sync method

With `p` the playhead where playback started, `c0` the capture time of file sample 0, `(T1, N1)`
the first clock reading (timeline time audible at monotonic `N1`), and `o` the
`recordingLatency` preference, all converted to flicks with integer math:

```
lead      = (N1 − c0) − (T1 − p)       file time of the sample captured while p was audible
source_in = lead + o
if source_in >= 0:  clip.start = p,               clip.source_in = source_in
else:               clip.start = p − source_in,   clip.source_in = 0
source_in is rounded to the nearest file sample (sample_offset at the file's rate).
```

Why it is right: the user speaks in reaction to what reaches their ears at DAC time; the capture
timestamp is the ADC time of their voice. Mapping capture time onto the timeline through the
output clock (which already includes the output latency in `at_dac`) puts the voice where they
heard the cue. `lead` is normally positive (writing starts before the preroll ends, 100–300 ms),
so the clip starts exactly at the playhead and the pre-roll stays in the file: trimming the clip's
left edge reveals it. If playback never started (empty timeline), `(T1, N1) = (p, start_nanos)`.
Clock drift between the two devices is not corrected (≤ 30 ms per 10 minutes at 50 ppm).

The alignment is one pure function, `engine::audio::record::place_take(c0, t1, n1, p, o,
rate) -> (Time, Time)`, unit-tested on a table of cases.

### 5.6 Generated-media folder (`src-tauri/src/generated_media.rs`)

`generated_dir(file_path: Option<&Path>, audio_dir: Option<PathBuf>) -> PathBuf`: the project's
`<folder>/<stem> audio/` if the project has a file and the folder can be created and written,
else `audio_dir/Cutframe/`, else `<app data>/media/`. `unique_path(dir, stem, "wav")` adds
` (2)`, ` (3)`. File names are sanitised (characters invalid on Windows replaced by `_`). The new
asset's `MediaPath.relative` is filled on the next save as for any media, so a project folder
copied with its `… audio` subfolder keeps working.

## 6. UI impact

### 6.1 Fade handles (`ui/src/features/timeline/fadeHandles.ts`, `renderer.ts`, `pointer.ts`)

- Pure module: `fadeHandleX(clip, viewport)`, `fadeHandleHit(x, y, …) -> { clip, edge, fade,
  maxFade } | null`, `fadeDragValue(start, dx, flicksPerPixel, frame, fine)` (frame-snapped,
  clamped to `0..=duration − otherFade`, Rust clamps again).
- Drawn on clips with `audio` when the lane is at least 28 px tall: a 7 px square handle at the
  top of the body at `start + fadeIn` and `end − fadeOut`, and the fade as a line from the body's
  bottom corner to the volume line at the knee, with the area above it shaded. Handles of clips on
  locked tracks are dimmed and not hit.
- Hit priority: transition blocks → fade handle (top 8 px band of the body) → volume point →
  volume line → trim zones → body. Readout pill: "Fade in 1.2 s".

### 6.2 Rubber band (`volumeLine.ts`, `renderer.ts`, `pointer.ts`)

- An animated volume is drawn as the real curve: points at keyframe times, segments by easing —
  `linear` a line, `hold` a step, named and Bézier easings a `bezierCurveTo` through the
  segment box using `PRESET_BEZIER` / the keyframe's points (`features/keyframes/easing.ts`; the
  value is linear in gain and the line's y is linear in percent, so the drawn curve is exact; this
  draws, it does not evaluate model values). Before the first and after the last point the line
  holds. Points are 6 px circles; the line is no longer dimmed.
- `volumePointHit(...)` → `{ clip, key, gain }`; `volumePointDrag(start, dx, dy, …) -> { time,
  value }` (time frame-snapped and snapped to the clip's other points ±8 px unless Alt; value as
  `volumeDragGain`).
- Ctrl/Cmd+click on the line (static or animated) → `toggleKeyframe([{ clip, target: { kind:
  "clip", property: "volume" } }], timelineTime)`. On a point it removes it (toggle). Dragging a
  segment of an animated line does nothing (cursor hints Ctrl+click); dragging a static line keeps
  today's behaviour.
- Right-click a point → context menu **Delete point** (`removeKeyframes`). The menu goes through
  `usePreviewOccluder` like the other timeline menus.

### 6.3 Track volume, master volume and meters

- `TrackHeaders.tsx`: for video and audio tracks a compact volume value ("100 %") next to the mute
  toggle; click opens a popover (`VolumePopover`, shared with the master strip) with the slider,
  number field and dB readout, built on the inspector's `volumeToSlider` / `volumeFromSlider` /
  `formatDecibels` and the slider gesture helper (`sliderGesture.ts`). A 3 px meter bar along the
  header's bottom edge.
- `MasterStrip.tsx` (new, right edge of the timeline panel, 28 px): stereo vertical meter with
  dB ticks (0, −6, −12, −24, −48), clip light, **Master** button opening the popover.
- `ui/src/features/audio/meters.ts` (new store + pure math): keeps the last `audio-levels`,
  converts to dB (`20 log10`, floor −60 dB), peak hold 1 s, fall-off 24 dB/s evaluated per
  animation frame, clip latch until clicked. Paused playback → the zero event → bars fall.
- Inspector → `AudioSection.tsx`: **Pan** slider (−100…100, labels "L", "C", "R", detent ±3 at
  centre), `setClipProperty({ property: "pan" })`, mixed selections show "—".

### 6.4 Voiceover panel (`ui/src/features/voiceover/`)

- `VoiceoverPanel.tsx` takes the inspector column while open (the inspector returns on close).
  Contents: device select (`listAudioInputs`, the remembered `recordingInput` or the default),
  channel select (shown when the device has ≥ 2 channels: "Both (mixed)", "Input 1", "Input 2"),
  horizontal input meter from `recorder-status`, "No signal" hint after 3 s of `peak == 0`
  (platform-specific text), countdown toggle, "Play timeline sound" toggle, Record / Stop /
  Discard, elapsed time, problem banner (`deviceLost`, `writeFailed`, `droppedAudio`).
- `recorderMachine.ts` (pure, tested): `closed → opening → monitoring → countdown → recording →
  finishing → monitoring`, Escape during countdown returns to monitoring, Escape/Space during
  recording = Stop.
- Opening the panel calls `openRecorder`; closing it (or leaving the editor) `closeRecorder`.
  The panel never overlaps the preview, so no occluder.
- The latency correction lives in **Preferences → Audio** ("Recording latency correction",
  ms, −200…500) with a short explanation.
- The `recording` flag in the app store disables timeline pointer input, the inspector, menus
  and shortcuts other than Stop.

### 6.5 Extract audio (`ui/src/features/media-bin/`)

Context-menu item **Extract audio** on video items whose `MediaView` has an audio stream (also on a
multi-selection: every such item) → `extractAudio(ids)`; progress in the existing jobs toast;
`media-job-report` outcomes reuse the import's toast texts.

### 6.6 Beat markers and snapping

- `ui/src/features/timeline/beatMarker.ts` (pure): `beatTarget(tracks, selection, playhead)`
  implements the order of §2; the action `add-beat-marker` (**B**, scope timeline, enabled while
  paused or playing, disabled while recording) calls `addClipMarker(clip, playhead − clip.start,
  "", BEAT_MARKER_COLOR)` with the drawn (extrapolated) playhead time.
- `editDrag.ts` `snapTargets` adds the absolute times (`clip.start + marker.time`) of the clip
  markers of every clip not in the moving group. The trim and move code is otherwise unchanged.

### 6.7 Strings

Every new string goes into `en.ts` and `pl.ts` in the same change: menu items (Record voiceover…,
Extract audio, Delete point), panel labels and hints, problem texts, history labels, track/master
volume, pan labels, preference texts, the toast for **B** without a clip, the `microphoneBlocked`
error text (Windows and macOS variants).

## 7. Project file

- `CURRENT_SCHEMA_VERSION` **15 → 16**. Step `audio_basics_step(value, 16)` (self-contained, so a
  parallel schema change only renumbers it): writes `"volume": 1.0` into every track that lacks
  it, `"masterVolume": 1.0` into the project, `"pan": 0.0` into every clip's `audio` object, and
  sets `schemaVersion`. Reading stays tolerant (`serde(default)`), but the bump makes an older app
  refuse a file with these values (`TooNew`) instead of dropping them on save.
- Fixtures: `crates/app-core/tests/fixtures/project-v16.json` (a track at 50 %, master 80 %, a
  panned clip, a keyframed volume): load → save gives the same JSON. The v15 fixture migrates
  with exactly the three defaults added and `schemaVersion` changed.
- Preferences: version bump for the five recording fields (defaults on read).

## 8. Performance budget

Reference: the playback.md §11 machine (Windows 11, mid-range iGPU), `--release`.

| Scenario | Budget | Measured by |
|---|---|---|
| Mixer with track volume, pan, master and levels | ≤ 5 % more time per block than before; still 0 underruns over 10 minutes of the 1080p30 4-track project | `mix_block` bench (criterion-free timing test, 10 k blocks) and the playback 5 s log (`underruns`, `ring_min_fill`) |
| `audio-levels` | ≤ 30 events/s, ≤ 1 KB each; main-thread cost ≈ 0 (emitted from the render thread) | event counter in the e2e build |
| Input callback | ≤ 2 % of the buffer period, 0 allocations | counting-allocator test; `InputCallback` timing in the recorder's 5 s log |
| Recording while playing the 1080p30 project | 0 dropped input frames and 0 output underruns over 10 minutes; ≤ 12 MB/min written | `droppedAudio` never raised; recorder log |
| Recording sync (wired device, loopback) | click onset in the take within ±10 ms of the timeline click; ≤ 1 frame (33 ms) after 10 minutes | manual loopback test (§9) |
| Extract audio | `long-1080p-h264-5min.mp4` in ≤ 5 s | job duration in the log |
| Timeline drawing with handles and curves | no change to the timeline frame time with 200 clips (< 1 ms per frame on the canvas) | existing renderer benchmark test |

## 9. Test plan

**`app-core`** (`cargo test -p app-core`):

- `SetTrackVolume` / `SetMasterVolume`: range, non-finite rejected, undo/redo, works on a locked
  track, gesture `update`s coalesce into one entry, `changes()` false for the same value.
- `PropertyValue::Pan`: range (no clamping), clips without audio skipped, reset to 0,
  `DetachAudio` and attribute paste carry it; `pan_gains` table (−1, −0.5, 0, 0.5, 1) and a
  proptest that gains are in `0..=1` and the near side is 1.
- `SetVolumeKeyframe`: time and value in one step, frame rounding relative to the timeline,
  clamping into the clip, collision error, easing kept, undo; proptest that the keyframe list
  stays sorted and inside the clip.
- `AddVoiceover`: one entry adds asset + track (top of the audio section) + clip with the given
  `source_in`; undo removes all three; redo restores the same ids; bad times rejected.
- Migration 15 → 16 with the v15 fixture; v16 round-trip; out-of-range values fail to load.

**`engine`**:

- Mixer (`mix.rs` tests, `Constant` provider): track volume scales, a 0 track is not read, master
  scales and is applied before the clamp, pan on a stereo and a mono-duplicated voice, levels:
  track peak = post-gain peak, master > 1 reported before the clamp, scrub grains apply the gains.
- Level ring: frames become due by clock reading (fake `ClockSource`), stale session/seek frames
  dropped, loop wrap (older epoch) folds, full ring drops new frames.
- Export parity: an audio-only WAV export of a fixture project with a track at 50 % and pan −1
  has the expected per-channel RMS (golden numbers, tolerance 0.1 dB). No golden frames: nothing
  renders differently.
- Recorder: `InputCallback` under the counting allocator; chunking and `InputChannel` downmix;
  `dropped_before` turns into silence of the right length in the file; `place_take` table
  (positive and negative lead, latency correction, no clock reading); WAV header valid after a
  simulated crash (writer dropped without finalising after one flush, file probed by FFmpeg).
- Extract: the WAV of a fixture media equals `AudioReader`'s output sample for sample
  (`i16`-quantised), length = duration at the stream rate.

**`src-tauri`**:

- Extract job with the import tests' `FakeHost`: one `extractAudio` entry, `media-job-report`
  order, duplicate extraction reported `alreadyImported` and its file deleted, cancel deletes
  files and adds nothing.
- Recorder controller with a fake input source (a trait over the cpal stream, so CI needs no
  microphone) and the null output: start → stop adds one clip at the playhead on a new track;
  discard deletes the file; device lost keeps the take.
- `generated_dir` / `unique_path`: saved, unsaved, unwritable folder fallback, collisions,
  sanitised names.

**`ui`** (Vitest): `fadeHandles.ts` (geometry, hit priority over trim, clamping), `volumeLine.ts`
(curve segments per easing, point hit, 2-D drag math, Ctrl+click target time), `meters.ts` (dB,
hold, fall-off, clip latch), `recorderMachine.ts`, `beatMarker.ts` (pick order), `editDrag.ts`
snapping to clip markers, `TrackHeaders` and `MasterStrip` component tests (popover sends a gesture
and commits once), `AudioSection` pan, i18n parity of `pl.ts`.

**e2e** (`pnpm e2e`, `CUTFRAME_TEST_MEDIA`): extract audio from `phone-1080p-h264-sdr-30s.mp4`
appears in the media panel and undoes in one step; track volume and pan change and survive save
and reopen; a fade handle drag sets `fadeIn`; Ctrl+click adds a volume point and a drag moves it;
**B** while playing adds a clip marker on `audio-song-44k-stereo-2min.mp3`. Recording: the spec
skips unless an input device exists; it records 3 s and checks the new track (sync is not checked
in e2e).

**Manual** (owner's PC, before the release tag):

- Loopback sync: put `audio-song-44k-stereo-2min.mp3` on the timeline, play through speakers
  next to a wired microphone, record 30 s with timeline sound on, compare a transient in the take
  with the same transient in the song (waveform zoom): within ±10 ms. Repeat with Bluetooth
  headphones and the latency correction.
- Windows: microphone privacy off → `microphoneBlocked` hint; unplug the USB mic while recording
  → take kept, `deviceLost`.
- macOS (friend's Mac, ADR-0010): first record shows the permission prompt with our text; denial
  gives the "No signal" hint. Marked "not manually tested" if no Mac is available.

**devops:** the macOS CI job with `-f package=true` checks that the bundle's `Info.plist` contains
`NSMicrophoneUsageDescription` (`scripts/check-macos-bundle.sh`); `cargo deny` with `hound`.

## 10. Diagrams

### 10.1 Recording a voiceover

```mermaid
sequenceDiagram
  actor U as User
  participant UI as Voiceover panel
  participant IPC as src-tauri commands
  participant R as audio-recorder thread
  participant IN as Input callback (RT)
  participant T as Transport / AudioEngine
  participant J as Job pool
  participant D as Document (app-core)

  U->>UI: open panel
  UI->>IPC: openRecorder(input, channel)
  IPC->>R: open device
  R->>IN: build input stream
  loop every device buffer
    IN-->>R: InputChunk (capture_nanos) via rtrb
  end
  R-->>UI: recorder-status (monitoring, peak) 30 Hz
  U->>UI: Record
  UI->>UI: countdown 3-2-1
  UI->>IPC: startRecording(timelineSound)
  IPC->>R: start (start_nanos)
  IPC->>T: pause if playing, play from playhead p (no loop)
  R->>T: clock.now() until first reading (T1, N1)
  R-->>UI: recorder-status (recording, recorded)
  U->>UI: Stop / Space / Escape
  UI->>IPC: stopRecording()
  IPC->>T: pause
  IPC->>R: finish file
  IPC->>J: probe WAV, place_take(c0, T1, N1, p, o)
  IPC-->>UI: JobId
  J->>D: edit_when_idle(AddVoiceover) - one undo step
  D-->>UI: project-changed (new "Voiceover N" track)
  J-->>UI: job-finished
```

### 10.2 Meters

```mermaid
sequenceDiagram
  participant F as audio-feeder
  participant LR as level ring (rtrb)
  participant CB as output callback (RT, unchanged)
  participant RT as render thread (tick reporter)
  participant UI as meters store

  F->>F: mix_block(..., Some(levels))
  F->>CB: AudioBlock via output ring
  F->>LR: LevelFrame(session, seek, epoch, time, levels)
  CB->>CB: publish ClockSample (DAC time)
  loop each tick, at most 30 Hz
    RT->>LR: take_levels(): fold frames audible by clock.now()
    RT-->>UI: audio-levels { master, tracks }
  end
  RT-->>UI: audio-levels (zeros) on stop
  UI->>UI: dB, peak hold, fall-off per animation frame
```

### 10.3 Recorder states

```mermaid
stateDiagram-v2
  [*] --> Closed
  Closed --> Monitoring: openRecorder
  Monitoring --> Countdown: Record (UI only)
  Countdown --> Monitoring: Escape
  Countdown --> Recording: startRecording
  Monitoring --> Recording: Record with countdown off
  Recording --> Finishing: stopRecording / device lost
  Recording --> Monitoring: discardRecording
  Finishing --> Monitoring: job-finished
  Finishing --> Closed: device was lost
  Monitoring --> Monitoring: openRecorder (other device or channel)
  Monitoring --> Closed: closeRecorder / device lost
```

### 10.4 Gain path of one voice

```mermaid
flowchart LR
  PCM[voice PCM stereo] --> G[x clip volume x fade, ramped]
  G --> P[x pan gL, gR]
  P --> TV[x track volume]
  TV --> TP{{track peak}}
  TV --> S[sum of voices]
  S --> M[x master volume]
  M --> MP{{master peak}}
  M --> C[clamp -1..1] --> OUT[device ring / encoder]
```

## 11. Task breakdown

Order: B1 → F1, F2 (F1 needs nothing new; F2 needs B1) → B2 → F3 → B3 → F5 → B4 + D1 → F4.
F6 is independent (UI only) and can go any time. Each step is its own commit with `pnpm check`;
IPC steps run `pnpm bindings` and tell `frontend` what changed.

**backend**

1. **B1 Model, commands, migration.** `Track.volume`, `Project.master_volume`, `AudioProps.pan` +
   `pan_gains`, validation, `PropertyValue::Pan` / `PropertyKey::Pan`, `SetTrackVolume`,
   `SetMasterVolume`, `SetVolumeKeyframe`, `AddVoiceover`, the four `HistoryLabel`s, schema 16
   step + fixtures. IPC: `set_track_volume`, `set_master_volume`, `set_volume_keyframe`,
   `TrackView.volume`, `ProjectView.masterVolume`; `pnpm bindings`.
2. **B2 Mixer and meters.** Track volume, pan, master in `mix_block` / `mix_scrub`; `MixLevels`;
   export and transcription callers pass `None`; level ring in the feeder; `take_levels`;
   `audio-levels` from the tick reporter. Mixer, level-ring and export-parity tests.
3. **B3 Extract audio.** `engine::audio::wav` (`hound`, add to the workspace, `cargo deny`),
   `generated_media.rs`, `extract_audio` command and job, `ExtractAudio` batch,
   `media-job-report`, `JobStage::ExtractingAudio` doc.
4. **B4 Recorder.** `engine::audio::record` (`list_inputs`, `InputCallback`, `InputChunk` ring,
   recorder thread, WAV writing, `place_take`), the input source trait for tests, the transient
   "timeline sound off" flag in `AudioEngine`, `src-tauri/src/recorder.rs` with
   `list_audio_inputs`, `open_recorder`, `close_recorder`, `start_recording`, `stop_recording`,
   `discard_recording`, `recorder-status`, `IpcError::MicrophoneBlocked`, the five preferences
   fields + preferences version bump.

**frontend**

1. **F1 Fade handles** (`fadeHandles.ts`, renderer, pointer) over `setClipProperty(fadeIn /
   fadeOut)`.
2. **F2 Rubber band keyframes:** curve drawing, points, Ctrl/Cmd+click → `toggleKeyframe`, drag →
   `setVolumeKeyframe`, context menu → `removeKeyframes`.
3. **F3 Mixer controls and meters:** track volume in `TrackHeaders`, `MasterStrip`,
   `VolumePopover`, `meters.ts` on `audio-levels`, Pan in `AudioSection`.
4. **F4 Voiceover panel:** `listAudioInputs`, `openRecorder`, `closeRecorder`, `startRecording`,
   `stopRecording`, `discardRecording`, `recorder-status`, countdown, `recording` flag, toolbar
   button and Edit menu item, Preferences → Audio latency field (`setPreferences`).
5. **F5 Extract audio action** in the media panel: `extractAudio`, job toast, report texts.
6. **F6 Beat marker shortcut** (**B**, `beatMarker.ts`, `addMarker`) and clip markers as snap
   targets.

**devops**

1. **D1** `src-tauri/Info.plist` with `NSMicrophoneUsageDescription` (English text: "Cutframe
   records voiceovers from your microphone."), a check in `scripts/check-macos-bundle.sh`, the
   macOS CI job with `-f package=true` green before the push.

**orchestrator:** catalog rows (F2.76 and F2.84 `done` with evidence; the rest after
implementation), `docs/architecture/09-audio-and-playback.md` (mixer gain path, level ring,
recorder thread) and `05-ipc-contract.md` updated by the implementing agents.

## Risks

- **Bluetooth output latency** is often misreported by the driver; takes then land 100–250 ms
  late. Mitigation: the latency correction preference and the manual loopback check.
- **WASAPI input timestamps:** cpal derives `capture` from the device position and QPC; if a
  driver reports nonsense, sync is off by its error. The loopback test catches it; the fallback is
  the latency correction.
- **Different input and output clocks** drift (≤ 30 ms per 10 minutes); accepted for voiceovers.
- **Many audio tracks:** tracks past 32 sounding ones have no meter (fixed-size levels).
- **Files outside the project's control:** undoing a take or an extraction leaves its WAV on disk,
  as an undone import leaves its file. No cleanup in this task.

## Open questions for the user

1. Is **B** right for the beat-marker tap, and should a whole tapping pass be one undo step
   instead of one per tap?
2. Should generated audio (voiceovers, extracted audio) go to a folder you choose in Preferences
   instead of next to the project / Music\Cutframe?
3. Do you have footage with the microphone on one channel only (camera or interface)? Then a
   per-clip "Left only / Right only / Mono" setting would be worth adding.
4. Do you want a simple limiter on the master (no hard clipping when you push the volume) or
   loudness normalisation for YouTube (−14 LUFS)? Both are out of scope here.
5. Do you record long voiceovers (over 10 minutes) where a 30 ms drift would matter?
6. Should a recording also be possible without playback (record at the playhead over a paused
   timeline)? This design always plays the timeline while recording.

## Answers (user, 2026-12-21)

1. **B** with one undo step per tap: keep as built.
2. Generated audio stays next to the project (else `Music\Cutframe`): keep as built; no
   preference.
3. Yes, assume one-channel microphone footage: a per-clip channel mode (stereo / left / right /
   mono / swap) is designed in `audio-polish.md` §3, §5.3.
4. Both, as well as possible: a master true-peak limiter at −1 dBTP, a live loudness meter and a
   whole-timeline measurement against −14 LUFS (`audio-polish.md` §5.1, §5.2). Automatic
   normalisation was weighed and not adopted; a one-click master change is offered instead.
5. Yes, assume 30+ minute voiceovers: input/output clock drift is measured and the take is
   resampled after recording (`audio-polish.md` §5.5).
6. Yes: recording over a paused timeline at the playhead (`audio-polish.md` §5.4).
