# 02 — Domain model

> **Audience:** `backend` and `architect` first, `frontend` second. The data every other part of the
> system is built on: project, tracks, clips, media, time, properties and the invariants that must
> hold for a project to be valid.

---

## 1. Where it lives and what it may do

The model is `crates/app-core`. It is plain data plus pure rules:

- types derive `Serialize`/`Deserialize` (and `specta::Type` behind the `specta` feature, which is
  what exports `ui/src/bindings.ts`);
- no file I/O, no clocks, no threads, no GPU, no FFmpeg — those are the shell's or the engine's job;
- nothing mutates a `Project` directly: every change goes through a `Command` applied by a
  `Document` ([03](03-edit-model.md));
- `testing/` (tests and the `test-support` feature only, never in the app) generates projects:
  `long_project(500)` is the one-hour timeline of the benchmark in `src-tauri/src/bench.rs`
  (design [performance.md](../design/performance.md) §5).

```mermaid
flowchart LR
  project["Project"] --> settings["ProjectSettings"]
  project --> background["CanvasBackground"]
  project --> tracks["Track x N"]
  project --> media["MediaAsset x N"]
  tracks --> clip["Clip x N"]
  clip --> source["ClipSource"]
  clip --> visual["VisualProps"]
  clip --> audio["AudioProps"]
  source --> media
  source --> color["Rgba8"]
  background --> media
```

## 2. `Project` — the aggregate

`crates/app-core/src/model.rs:60`:

| Field | Type | Meaning and invariant |
|---|---|---|
| `schema_version` | `u32` | Always `CURRENT_SCHEMA_VERSION` (23) in memory; a loaded older file was migrated first ([04](04-persistence-and-lifecycle.md) §4) |
| `id` | `ProjectId` | UUID v7, stable across saves; the home screen and recovery use it |
| `name` | `String` | Not empty (`ValidationError::EmptyName`); shown in the window title |
| `settings` | `ProjectSettings` | Canvas size, frame rate, sample rate — the render/export target, not an edit |
| `background` | `CanvasBackground` | `color`, `blur { amount }` or an image `media`; what fills the canvas behind the main track |
| `main_track` | `TrackId` | Must be an existing **video** track; it cannot be removed, moved or turned into another kind |
| `magnetic` | `bool` | While on, the main track has no gaps: clips are contiguous from time 0 |
| `tracks` | `Vec<Track>` | Top to bottom as drawn: overlays (video and text), then the main track, then audio |
| `media` | `Vec<MediaAsset>` | Import order; the media panel sorts its own view |
| `markers` | `Vec<Marker>` | Timeline markers (F2.88): sorted by `time`, unique ids, times from the timeline start |
| `master_volume` | `f32` | Linear gain of the whole mix before the final clamp, `0..=MAX_TRACK_VOLUME` (4); 1 = unchanged; not animatable (F2.81, schema v16; `ValidationError::MasterVolume`) |
| `master_limiter` | `bool` | The master true-peak limiter (ceiling −1 dBTP) after the master volume; default on, also for migrated files (schema v17, design `audio-polish.md` §3) |
| `luts` | `Vec<LutItem>` | Imported `.cube` LUTs (task 0540): `{ id: LutId, name, path: MediaPath }`, unique ids, non-blank names; referenced like media (relative path written on save), unused entries kept |
| `motion_paths` | `Vec<MotionPath>` | Measured camera motion per media (task 0770, §6.5); omitted when empty |
| `object_removals` | `Vec<ObjectRemoval>` | Objects taken out of videos (task 0940, §6.7); omitted when empty |
| `upscales` | `Vec<Upscale>` | Larger pictures of videos (task 0980, §6.10); omitted when empty |

`Project::new(name)` creates exactly one magnetic video main track ("Video 1") and one audio track
("Audio 1"), an empty media list and the default settings (1920×1080, 30 fps, 48 kHz).

### Track sections

The order of `tracks` is not cosmetic; it decides where a new track may go and which tracks
composite over which:

```
index 0 .. main_index-1     overlay tracks: TrackKind::Video, Text, Caption or Adjustment
index main_index            the main track (always TrackKind::Video)
index main_index+1 .. end   audio tracks: TrackKind::Audio
```

`timeline::section_index` (`crates/app-core/src/timeline.rs:36`) clamps a requested insertion index
into the section that fits the kind, so `AddTrack` can never break the order. Higher tracks
composite over lower ones; the main track is the one the rest of the timeline follows.

## 3. `Track` and `Clip`

`Track` (`model.rs:110`): `id`, `kind`, `name`, `muted`, `hidden`, `locked`, `volume`, `audio`, `clips`. Clips
are **sorted by `start` and never overlap**; `locked` means edits skip the track entirely and its
clips never follow the main track. `volume` (F2.81, schema v16) is the linear gain of every voice of
the track, `0..=MAX_TRACK_VOLUME` (4), not animatable; meaningful on tracks that can sound, kept but
ignored on the others (`ValidationError::TrackVolume`). Like mute it is a mix control, so
`SetTrackVolume` works on locked tracks. `audio: TrackAudio` (F3.16, F3.24, schema v21,
`audio_fx.rs`) is the rest of the mixer strip: `pan`, `equalizer`, `compressor` and `ducking`
(`Trigger` by default, `Ignore`, or `Duck` with its settings); neutral values are not written.

`Clip` (`model.rs:138`):

| Field | Meaning |
|---|---|
| `id` | `ClipId`, UUID v7, unique across the project |
| `name` | Display name (file name, "Colour", the text of a title, or a user rename) |
| `color` | `Option<Rgba8>` colour label shown on the clip (F2.92); `None` keeps the track's default |
| `markers` | Clip markers (F2.89): sorted by `time`, unique ids, offsets from the clip's start, always inside `0..=duration` |
| `start`, `duration` | Timeline position and length in flicks; `end() = start + duration` |
| `source` | What it shows or plays: `media { media, source_in, speed, reverse, loop_len, curve }` (`curve`: a speed curve, §"Speed curves" below, omitted when absent; `loop_len` set only for animated stills, which repeat `0..loop_len`; design `stickers-shapes.md` §3.2), `freeze { media, source_time }` (a held still of a video, video tracks only, no sound), `color { color }`, `text { content, style: TextStyle, words: Vec<CaptionWord>, spans: Vec<TextSpan> }` (§6.1, §6.2, §6.3; `spans` omitted when empty), `shape { style: ShapeStyle }` (a vector rectangle, ellipse, arrow or line, video tracks only, design `stickers-shapes.md` §3.3) |
| `link` | `Option<LinkId>`: every clip of one link group moves, trims, splits and deletes together. A group with fewer than two members is normalised away |
| `group` | `Option<GroupId>` (F2.91, schema v18): the clips of one group select, move, delete and copy together, but trim and split one by one. Members may share a track; a clip is in one group at most. At least two members (`ValidationError::GroupTooSmall`, `timeline::normalize_groups`) |
| `visual` | Present **exactly** on clips of video, text and caption tracks (never on adjustment clips) |
| `audio` | Present on clips that make sound: audio-track clips, and video-track media clips whose media has audio that was not detached |
| `effects` | `Vec<EffectInstance>` in render order (task 0540): filters, `adjust` and effects. Only clips that draw (`visual`) and adjustment clips hold them; instance ids are unique in the project |
| `transition` | `Option<Transition>` (task 0550, schema v11): the transition into the next clip of the track. Only on video-track clips whose next clip starts exactly at `end()` |

In memory a `Clip` is its `start` plus an `Arc<ClipFields>` with every other field (task 0700, design
[`performance.md`](../design/performance.md) §5). Fields are read and written as if they were its own
(`Deref`, and `DerefMut` with `Arc::make_mut`); copies share them until one is written, and a move
writes only `start`. New clips with fields of their own are built as
`Clip::from(ClipFields { .. })`. The file format and `Debug` output show one flat clip.

**Effects on clips (task 0540, `crates/app-core/src/effects/instance.rs`, design `effects.md` §4.2
and the 0540 addendum).** An `EffectInstance` is `{ id: EffectInstanceId, effect: EffectRef,
enabled, mix: Animated<f32>, params: BTreeMap<String, Animated<ParamValue>>, lut: Option<LutId> }`.
`params` is sparse: only values that differ from the manifest default are stored. `mix` (0..=1) is
the filter intensity; packages with `"mix": false` (`adjust`) ignore it. `lut` names a
`Project.luts` entry and is allowed only on packages with `"lut": true`. A package with a `matte`
block reads the clip's matte (§6.7), one with `"faces": true` the points of its faces (§6.8). Copies of a clip (split,
paste, duplicate, freeze) get instance ids derived from the clip and the original id
(`derive_instance_id`), so redo recreates the same ids. `ClipSource::Adjustment {}` is an
**adjustment clip**: it lives on a `TrackKind::Adjustment` track, has neither `visual` nor `audio`,
and its effects grade everything composited below it for its time range. Commands are in
`command/effects.rs` (`AddEffect`, `RemoveEffects`, `MoveEffect` (task 0570), `SetEffectEnabled`, `SetEffectParam`,
`ResetEffect`, `AddAdjustmentClip`, `ApplyEffectToAll`, `AddLut`, `SetEffectLut`, `SetLutPath`);
keyframes on effect parameters are `AnimTarget::Effect { effect, param }` (`param` `"mix"` is the
intensity). `app_core::lut::parse_cube` parses `.cube` text; `app_core::adjust` holds the CPU
formulas of white balance, exposure and levels and the auto-adjust analysis.

**Transitions (task 0550, `crates/app-core/src/transition.rs`, design `effects.md` §4.2, §4.5).**
A `Transition` is `{ effect: EffectRef, duration, params: BTreeMap<String, ParamValue> }` (sparse,
static: transitions are driven by progress, not keyframes), stored on the **left** clip of a cut.
Its window is centred on the cut `c = left.end()`: `a = floor(duration / 2)` before it,
`b = duration - a` after it, `[c - a, c + b)`. The timeline never changes length: in the window
the left clip continues past its end and the right clip starts before its start (handles,
`Clip::handle_sample_time(t_n, frame, media_len)`: `frame_sample_time` inside the clip, the same
speed/direction mapping outside it, clamped to `0..=media_len - 1` so missing media holds the edge
frame; freeze frames return their still, images run on from 0). A side's properties evaluate at
`Clip::handle_local_time(t)` (`t - start` clamped into the clip). `active_transition(track, t)`
returns the transition whose window contains `t` with both sides, the window start and the
progress. Invariants: the next clip starts exactly at `end()`, video tracks only, positive
duration, and for every clip `incoming b + outgoing a <= duration`. Commands keep at least
`MIN_TRANSITION_FRAMES` (2) frames and never change a neighbouring transition
(`allowed_durations`); validation does not check the frame grid, so a frame-rate change never
invalidates a project. Every command that changes track contents ends with
`timeline::finish_tracks`, which runs `transition::normalize_transitions` (drops transitions whose
cut is gone, shortens ones that no longer fit, earlier transitions first, dropping below two
frames) and then validates. Split gives the transition to the right half. Commands are in
`command/transitions.rs` (`SetTransition`, `SetTransitionDuration`, `SetTransitionParam`).
The render plan draws both sides and runs the transition package over them
([07](07-preview-and-render.md) §9.3).

`Marker` (`model.rs:70`) is `{ id, time, label, color }`. A project marker's `time` is a timeline
position; a clip marker's `time` is an offset from its clip's start, so it follows the clip through
moves, trims and splits (the retiming in `timeline.rs` carries it, dropping markers outside the new
range). Validation rejects unsorted lists, duplicate ids and times outside `0..=MAX_IPC_FLICKS` (the
timeline) or `0..=duration` (a clip). Only project markers are snap targets: a clip marker's absolute
time moves with its clip, so it is not a fixed point to snap against. Commands live in
`command/markers.rs` (design `timeline-productivity.md`).

The source mapping lives only in `Clip` (`model.rs`, design `clip-speed-audio.md` §3.2); commands and
the engine call these helpers and never compute source times themselves. `Speed` (`time.rs`) is an
integer percent (`10..=10_000`, 100 = 1x, rejected on load otherwise); all mapping is `i128` integer
math. With `p` = speed, `a = source_in`, `d = duration`, `o = t - start`:

- `Clip::source_end()` = `a + ceil(d × p / 100)`, the exclusive end of the used range (`None` for
  freeze, colour, text and shape).
- `Clip::source_time(t)` = `a + floor(o × p / 100)` forward, `source_end - 1 - floor(o × p / 100)`
  reversed, for `t` inside the clip; a freeze clip returns its `source_time`. At 1x forward this is
  the old `source_in + (t - start)`.
- `Clip::frame_sample_time(t_n, frame)`: the source time at the frame centre, the time a video layer
  samples (and a freeze frame copies).
- `Clip::sub_source(offset, duration)`: the source of a part of the clip (split, trim), keeping
  every content moment in place within one flick; reversed, the left part's `source_in` moves. With
  a speed curve it also moves the curve's `offset`, and every source time stays bit-identical.
- `Clip::extend_room(media_len)`: how far each edge can grow before the range leaves the media
  (trim clamps).
- `Clip::content_at(t)` / `offset_of_content(c)`: the anchor content of followers and its inverse.

A media clip with `loop_len` (an `animated` GIF/APNG/WebP still) repeats its source forever: with
`L = loop_len`, `source_time(t) = (a + o) mod L`, `source_end() == L`, `extend_room` is unlimited,
`content_at`/`offset_of_content` wrap the same way, and speed/reverse are forbidden (design
`stickers-shapes.md` §3.2).

**Speed curves** (F2.95, schema v19, `speed_curve.rs`, design `compound-group-speed-curves.md` §3).
`ClipSource::Media.curve: Option<SpeedCurve { points: 2..=16 { at, speed }, offset }>` is speed over
timeline time, linear between points, `10..=1000` percent, the end speeds held outside. A clip shows
the window `offset..offset + duration` of it. `SpeedCurve::source_at(u)` is the exact integral, one
floor of an `i128` rational; with `K(o) = source_at(offset + o) - source_at(offset)` the helpers above
use `a + K(o)` forward, `source_end - 1 - K(o)` reversed and `source_end = a + K(d - 1) + 1`; the
inverses bisect the monotone `K`. The private `Mapping` in `model.rs` holds both cases, and the
constant-speed formulas are unchanged. `Clip::speed_at(t)` is the rounded momentary speed, for
pacing only. With a curve `speed` is 1x; images and looping stills never have one
(`ValidationError::SpeedCurve`).

**Compound clips** (F2.90, schema v20, `command/compound.rs`, design `compound-group-speed-curves.md` §4).
`ClipSource::Compound { timeline: Box<Timeline>, source_in, speed, reverse, curve }` is a clip that
shows a timeline of its own: `Timeline { tracks, main_track, magnetic, markers }`. It sits on a video
track and always has `visual` and `audio`. The mapping above applies with the nested time as source
time; `Project::source_length(clip)` is the length of the media or of the content (the end of the
last nested clip), and a range past the content is valid and empty. Media, LUTs, tracked regions and
settings belong to the project only. `validate` recurses: project, track, clip and effect ids are
unique in the whole tree, links and groups are checked per timeline, and more than
`MAX_COMPOUND_DEPTH` (4) levels fail with `CompoundTooDeep`. `Project::clips()` walks the timeline,
`Project::all_clips()` everything inside compounds too: use it for questions about the project
(media use, missing files). A copy of a compound (split, paste, duplicate) gets nested ids derived
from the new clip id and the old id. `Project::media_in(from, to)` lists the media a range reaches,
through the trimmed and retimed window of every compound (the offline check of an export);
`Clip::nested_frame_time` says which moment inside a compound a frame shows (the render plan), and
`Project::playhead_between` moves a playhead between the timelines of two paths.

Images always have `speed` 1x and `reverse` false, so they still run from `source_in == 0`.

`source_in` is a **timestamp**, never a frame index (ADR-0002 §6): a variable-frame-rate source has
no single frame grid, so the renderer seeks by time.

## 4. Time

`crates/app-core/src/time.rs`:

- **Flicks.** `FLICKS_PER_SECOND = 705_600_000` (line 12). A flick divides every common frame
  period (including `30000/1001`) and every audio sample rate, so frame-accurate math stays integer.
- `Time(i64)` is the only time type in the model and in IPC. The UI receives it as a `number`.
- `MAX_IPC_FLICKS = 1 << 53` (line 16): JavaScript numbers are exact only within ±2^53, so the
  model refuses anything later (`CommandError::InvalidResult`, `ValidationError::TimeOutOfRange`).
  That is about 147 days of timeline.
- `Time::from_ticks` / `to_ticks` are the **only** bridge to FFmpeg timestamps: they take a
  `Rational` time base, round halves away from zero and saturate at `i64`.
- `Time::from_frames` / `to_frames` use `FrameRate::frame_duration()`, which is exact by
  construction because `FrameRate::new` rejects a rate whose period is not a whole number of flicks.
- `as_seconds_f64` exists for display and shaders only; it never goes back into the model.

| Type | Where | Rule |
|---|---|---|
| `Time` | model, IPC, commands | `i64` flicks |
| `Rational` | source frame rate, pixel aspect, FFmpeg time base | reduced, `num > 0`, `den > 0`; need **not** be flick-aligned (`2997/100` is fine) |
| `FrameRate` | project setting | reduced, positive, **flick-aligned**; `NTSC_30 = 30000/1001` is allowed, arbitrary values are not |

The split matters: a file may be 29.97 fps with a time base of 1/90000, which is a valid `Rational`
but not a valid `FrameRate`; a project may only use a rate whose frame period fits flicks exactly.

## 5. Identifiers

All ids are UUID v7 wrapped in a newtype (`id_type!`, `model.rs:9`), so they are sortable by creation
time and cheap to copy. `ProjectId`, `TrackId` and `ClipId` share **one id space**, which is why
`ValidationError::DuplicateId` can name a single violation. `MediaId` is an id in the same style, own
namespace. `LinkId` is deliberately **not** a unique id: every member of a link group carries the
same value; `GroupId` works the same way.

## 6. Properties

`crates/app-core/src/props.rs` stores every animatable value as `Animated<T>` (schema v3 on):

```jsonc
"opacity": { "value": 1.0 }                          // static: keyframes omitted when empty
"opacity": { "value": 1.0, "keyframes": [            // animated (task 0520): `value` is unused
  { "time": 0, "value": 0.0, "easing": "easeInOut" },
  { "time": 705600000, "value": 1.0, "easing": { "bezier": { "x1": 0.25, "y1": 0.1, "x2": 0.25, "y2": 1.0 } } }
] }
```

**Keyframes (task 0520, `crates/app-core/src/animation.rs`, design
[effects](../design/effects.md) §4.3).** `Animated::at(local)` is the single evaluation point: the
render plan, the mixer, `evaluate_clip` and the commands all call it. No keyframes: `value`; before
the first / after the last keyframe: that keyframe's value; between `k[i]` and `k[i+1]`:
`lerp(v_i, v_{i+1}, k[i].easing.ease(s))` with `s` the time fraction in `f64` from the integer
flicks, exactly `v_i` at `t_i`. Lookup is a binary search.

- `Easing`: `linear`, `easeIn` / `easeOut` / `easeInOut` (the CSS cubic-bezier constants), `hold`
  (keeps `v_i` until `t_{i+1}`), `bezier { x1, y1, x2, y2 }` (schema v8; `x` in `0..=1`, `y` in
  `-1..=2`, checked by `check`). `x(u) = s` is solved with 8 Newton steps and a bisection fallback in
  `f64`.
- `Interpolate` (`lerp(a, b, e)`, exact at `e = 0`): `f32`, `Vec2`, `CropInsets` per component,
  `Rgba8` per channel rounded. Rotation lerps raw degrees (0 to 720 spins twice). A new animatable
  type needs only this impl.
- Overshooting curves can leave a range; consumers clamp: `VisualProps::values_at(local)` returns
  `VisualValues` (opacity `0..=1`, scale magnitude `MIN_SCALE..=MAX_SCALE` keeping the sign, crop
  `>= 0` leaving `MIN_CROP_VISIBLE`), `AudioProps::volume_at` clamps to `0..=MAX_VOLUME`.
- Generic access: `Clip::visit_animated(&mut impl AnimatedVisitor)` runs on every animated
  property (retiming, speed scaling, freeze); `Clip::animated_mut(PropertyKey)` returns an
  `AnimatedMut` (`Scalar` / `Point` / `Insets`) for the keyframe commands, and
  `Clip::animated_target_mut(&AnimTarget)` also reaches effect parameters (`AnimatedMut::Param`,
  task 0540). Masks (0560) join the same way.
- Edits on `Animated`: `set_at` (static value, or the keyframe at a time), `add_key` (value
  evaluated there), `remove_key` (the last one's value becomes the static value), `clear(local)`,
  `cut_at` (a keyframe that changes nothing: the segment's curve split by de Casteljau
  subdivision), `window(from, to)` (trim/split), `scale_times` (speed), `map_times` (speed curves), `held_at` (freeze).

**Design.** Effect stacks, transitions, animations: [effects design](../design/effects.md) §4,
[ADR-0008](../adr/0008-effects-as-data.md).

**Clip animations (task 0580, `crates/app-core/src/effects.rs`, design §4.6).** `Clip.animations`
is `ClipAnimations { in?, out?, combo? }`; each `ClipAnimation { effect: EffectRef, duration }`
names an installed animation package and the window's length in flicks. A package's
`animation.motion` is data: curves over the window's progress `p` for `opacity`, `scale`,
`position` and `rotation` (the same `Easing` as keyframes). The render plan evaluates them per
frame at `local = t - clip.start` as modifiers on top of `VisualProps`: the in window runs from
the start, the out window ends at the clip's end (authored rest to gone), a looping combo repeats
every `duration`, a non-looping combo runs for the whole clip. When `d_in + d_out > duration`
(including one window longer than the clip) both windows scale by `duration / (d_in + d_out)` so
they never overlap incorrectly. A missing package or a package that does not fill the slot is
skipped (identity), never an error; setting a combo clears in and out (and either replaces a
combo) in one undo step. Schema v9 stores the three slots.

| Type | Fields | Range checked by `check(duration)` |
|---|---|---|
| `VisualProps` | `position`, `scale`, `rotation`, `opacity`, `crop`, `flip`, `fit`, `blend` (task 0560, not animated, omitted when normal), `stabilize` (task 0770, `{ level, zoom }`, omitted when off, §6.5), `frame_fx` (task 0780, `{ interpolation, motionBlur, denoise }`, not animated, omitted when nothing is set, §6.6), `removals` (task 0940, ids of removed objects, at most 4, omitted when empty, §6.7), `cutout` (task 0930, `CutoutSubject`, not animated, omitted for people, §6.8) | finite position; scale `0.01 <= abs <= 100` per axis (`MIN_SCALE`, `MAX_SCALE`; negative mirrors); opacity `0..=1`; crop insets `>= 0` with `left+right < 1`, `top+bottom < 1` |
| `AudioProps` | `volume`, `fade_in`, `fade_out`, `preserve_pitch` (time-stretch vs. tape-style resample off 1x, default true), `pan` (F2.83, schema v16: balance -1 left ..= 1 right, not animatable; `pan_gains()` is the capped equal-power law, unity at centre, never above 1), `channels: ChannelMode` (F2.83, schema v17: `stereo` / `left` / `right` / `mono` / `swap`, applied to the voice's stereo PCM before volume, fade and pan; `ChannelMode::map`; not animatable), `fade_in_curve` / `fade_out_curve: FadeCurve` (F3.22) and `fx: AudioFx` (F3.14-F3.19: noise reduction with its learned profile, pitch, enhancement, equaliser, compressor, voice effect; schema v21, not animatable, design `pro-audio.md` §3) | volume `0..=MAX_VOLUME` (4, i.e. +12 dB); fades `>= 0`, sum `<= duration`; pan `-1..=1` |

Keyframes are sorted, unique in `time` and inside `0..=duration`, with valid easings — the same
invariant holds after a trim or split retimes them (`timeline::retime_keyframes`, which inserts
boundary keyframes so the animation inside the clip is unchanged, and `timeline::scale_keyframes`
for speed changes; [03](03-edit-model.md) §7).

`fit` is `Fit` (contain), `Fill` (cover) or `Stretch`; `blend` is one of 13 `BlendMode`s (schema v12); `visual` is `None` on audio-track clips and
`audio` is `None` on colour and text clips.

### 6.1 Text style (task 0510, `crates/app-core/src/text.rs`)

A title's look is `TextStyle` (design `text.md` §3, ADR-0009). Lengths are relative so a title
looks alike on every canvas: `size` is a fraction of the canvas height (default 0.08), every
decoration length is in **em** (multiples of the font size), `wrap_width` in canvas widths, angles
in degrees clockwise (0 = right). Opacity is each `Rgba8`'s alpha.

The bundled styles, caption styles and templates are data next to it: `text/library.json`, read by
`text_library()` (task 1006). An entry's `style` holds only what differs from `TextStyle::default()`.

| Field | Range (constant) | Default |
|---|---|---|
| `font { family, weight, italic }` | family 1..=256 bytes; weight `100..=900` | `Noto Sans` (`DEFAULT_FONT_FAMILY`, bundled), 400, false |
| `size` | `0.01..=1` (`TEXT_SIZE_RANGE`) | 0.08 |
| `fill { color, gradient { enabled, to, angle } }` | angle `-180..=180` | white; gradient off, to `#ffd400ff`, 90 |
| `underline`, `case` (`asTyped`/`upper`/`lower`/`title`), `align` (`left`/`center`/`right`) | | false, asTyped, center |
| `letterSpacing` (em), `lineSpacing` (x size) | `-0.2..=1`, `0.5..=3` | 0, 1.2 |
| `wrap`, `wrapWidth` | width `0.05..=2` | true, 0.9 |
| `stroke { enabled, color, width }` | width `0..=0.3` em | off, black, 0.08 |
| `shadow { enabled, color, blur, distance, angle }` | blur, distance `0..=0.5` em | off, `#00000099`, 0.06, 0.06, 45 |
| `background { enabled, color, padding, cornerRadius }` | `0..=1` em each | off, `#000000b3`, 0.25, 0.2 |
| `glow { enabled, color, radius }` | radius `0.01..=1` em | off, `#ffffffcc`, 0.3 |
| `curve` | `-1..=1` (`CURVE_RANGE`); > 0 arch, < 0 smile, ±1 a half circle | 0 (straight) |

Sub-styles carry `enabled` instead of being `Option`, so switching an effect off keeps its values.
`content` is at most `MAX_TEXT_LEN` (10 000) bytes; empty content is valid (an empty, selectable
box). `TextCase::apply` gives the displayed string plus a byte map back into `content` (spans and
caption word ranges are source offsets). A family that is not installed renders with the default
family; the project keeps the name.

### 6.3 Rich text and reveals (task 0590, design `text-advanced.md`)

A text source's `spans: Vec<TextSpan>` formats parts of `content`: `TextSpan { start, end, style:
SpanStyle }` with byte offsets into the typed `content` and `SpanStyle { color, weight, italic,
underline, size }`, every field optional (absent = the clip's `TextStyle`; `size` is a factor
`0.25..=4` of `TextStyle.size`). Invariants (`spans_valid`, `ValidationError::TextSpans`): sorted,
non-overlapping, non-empty, on char boundaries, each with at least one override, at most
`MAX_TEXT_SPANS` (256). Pure helpers keep spans valid through edits: `remap_spans` (a char-level
Myers diff from the `similar` crate; typing inside or right after a span extends it, deleted text
shrinks it), `slice_spans` / `concat_spans` (caption split/merge, timeline blade),
`set_span_style` (a `SpanStyleValue` over a range: splits, fills gaps, drops empty spans) and
`normalize_spans` (merges equal neighbours). Commands: `SetText` remaps, `SetTextSpanStyle`
(history label `setTextFormat`, gesture-capable), `SetTextStyle` with `TextStyleValue::Curve` or
`Preset` (a whole style that keeps the karaoke highlight).

A **reveal** is an animation package property, not a model field: `animation.reveal { unit:
char|word, soft: 0..=8 }` (`RevealSpec`) in `effect.json` makes the package text-only
(`EffectManifest::text_only`, category `text`). `ClipAnimations::reveal_at` gives a
`RevealValue { unit, position, soft }` in the in or out window (cut: whole units; soft: 1/8
units); `reveal_units` counts the units of `content` (chars without whitespace and marks, or
caption tokens). Bundled: `typewriter`, `typewriter-out`, `word-by-word`, `letters-fade-in`.

### 6.2 Captions (task 0710, `crates/app-core/src/captions.rs`)

A caption track (`TrackKind::Caption`, overlay section, track name "Captions N") holds text clips
like a text track; only transcription and subtitle import create one. Its clips carry optional
**word timings** `words: Vec<CaptionWord>`: `{ start, end, byteStart, byteEnd }`, clip-local flicks
and a byte range of `content`. Words are timing annotations: sorted, non-overlapping in time and
bytes, inside `0..=duration`, on char boundaries, non-empty ranges, at most `MAX_CAPTION_WORDS`
(2 000), but they need not cover every token of the text. Titles and imported SRT/LRC have none.

`TextStyle.highlight: TextHighlight { enabled, color, boxEnabled, boxColor }` (defaults off,
`#ffd400ff`, off, `#e0245eff`) is the karaoke highlight of the spoken word (F3.04): paint only.

Pure helpers keep words valid through edits: `tokens`, `retime_words` (text edit: same token count
keeps times, else spreads the old span over the new tokens by char count), `spread_words`,
`shift_words` (trims: shift and clamp; a cut-off word becomes zero-length), `split_words_at`
(timeline split: the text divides at the first word after the cut), `active_word` (the engine's
lookup) and `segment` (transcript words to caption lines: pause, length, duration, sentence and
clause rules). `app_core::subtitles` parses SRT/ASS/LRC (with Windows-1250 decoding) and writes
SRT/TXT.

### 6.3 Tracked regions (task 0765, `crates/app-core/src/tracking.rs`)

A `RegionTrack` is a face (or any region) followed over **media time**: `samples: Vec<RegionSample
{ time, center, size }>` in the effect source space (upright picture, 0..1, sizes as fractions of
width and height), sorted, unique times, at most `MAX_SAMPLE_GAP` (1 s) apart. It is not stored in
the project: `vision::track_faces` makes it and `AddFaceBlurs` consumes it. `region_keyframes(clip,
track, options)` turns it into the keyframes of one region on one clip: candidates on the project
frame grid, each looked up at `Clip::source_time` (so trim, speed, reverse and freeze need no
special case), sizes padded (1.5 x 1.6) and clamped, thinned per visible run with
Ramer-Douglas-Peucker (0.004 centre / 0.008 size tolerance), and a `visible` lane of `Hold` keys
(1/0) where the region appears or disappears. `AddFaceBlurs` (history `blurFaces`) appends one
`privacy-blur` instance per visible track with `center`, `width`, `height` keyframed and `mix` =
`visible`; instance ids derive from a seed and the track index, so redo recreates them. No schema
change: the result is ordinary effect keyframes.

### 6.4 Stored tracked regions and followers (task 0766, design `region-tracking.md` §3)

Since schema v15 a tracked region can be **stored**: `Project.tracked_regions: Vec<TrackedRegion
{ id, media, kind: object | face, number, name?, track: RegionTrack }>` (omitted when empty). A
region belongs to a media asset (media time), not a clip, so trims, splits and speed changes keep
it valid; `Project::regions_of_clip(clip)` lists the regions of a forward or reversed media clip
(not loops) whose span meets the clip's used source range. Stored tracks are thinned
(`RegionTrack::thinned`: time-based RDP, 0.0005 centre / 0.002 size, never a gap over
`MAX_SAMPLE_GAP`). `Project::validate` checks unique ids, video media, `number >= 1` unique per
(media, kind), names of at most 100 characters, `track.check()` and the cap of 256 regions.
`RemoveMedia` also removes the media's regions (and its revert restores them). A region that the
cutout of a clip refers to (§6.7) cannot be removed (`CommandError::RegionInUse`).

Commands (`command/tracking.rs`, `command/effects/tracked.rs`): `AddTrackedRegion` (`trackObject`,
assigns the next number per media and kind), `RenameTrackedRegion` (`renameTrackedObject`, blank =
the default name), `RemoveTrackedRegion` (`removeTrackedObject`; keyframes made from it stay),
`FollowTrackedRegion` (`followObject`: replaces the follower's `position` lane with
`tracking::follow::follow_keyframes`, which maps the region's centre through the source clip's
placement on the canvas (`app_core::placement`) at each follower frame of the overlap, keeps the
follower's offset at the anchor time and thins with RDP), and `AttachTrackedRegion`
(`followObject`: keys an effect's point, plus `center`/`width`/`height`/`mix` of `privacy-blur` or
`center`/`width`/`height` of `mask`, with `KeyframeOptions::for_object`, which pads 1.1 and keeps
the box visible outside the span). The shell blurs a stored region with `AddFaceBlurs` and one
track under the label `blurTrackedObject`.

**Found faces** (task 0775, design `region-tracking.md` §14). `AddFoundFaces` (`findFaces`) stores
the tracks of one face analysis as regions of kind `face`, at most `MAX_FOUND_FACES` (64) per run and
never past the project's 256. `tracking::faces::plan_faces` matches them by box overlap with the
faces already stored, so a second run adds no duplicates, keeps names and numbers, and only grows a
face that was followed further. A face with a single sample belongs to photo clips and to freeze
frames of that moment, not to video clips. `AddFaceBlurs::for_regions` blurs 1 to
`MAX_BLURRED_REGIONS` (8) stored regions in one step, with the keyframe options of each region's kind
(`TrackedRegionKind::keyframe_options`: faces are padded 1.5 x 1.6 and unblurred where they are
gone); a region that already has a blur in the clip gets that blur rewritten, not a second one.
`EffectInstance.region` (optional) names the region an effect was made from. It is a label for the
UI: it changes no picture, and may point to a region that was deleted.

`app_core::placement` (moved from `engine::render::plan` in the same task) is the one source of
the source → canvas mapping: `source_placement(project, clip, t, catalog)` gives the layer's
`Affine2` and crop exactly as the render plan builds them, and `SourcePlacement::canvas_point`
maps a source UV to canvas pixels; the render plan and the preview overlay call it too.

### 6.5 Camera motion, stabilisation and reframe (task 0770, design `motion-analysis.md`)

`motion.rs`: `Project.motion_paths: Vec<MotionPath { media, start, end, samples }>` (schema v23) holds
the camera's motion over a media range: one step (shift, rotation, scale) per **source frame**, keyed by
its timestamp, packed to 12 bytes a frame and stored as base64. It belongs to the media, so trims,
splits and speed changes keep it valid. `validate` checks video media, rising times, the caps
(`MAX_MOTION_SAMPLES` 54 000 a path, `MAX_MOTION_PATHS` 256) and that no path lies inside another of its media;
`RemoveMedia` drops the media's paths and its revert restores them.

`VisualProps.stabilize: Option<Stabilize { level, zoom }>` turns it on for a clip.
`stabilize_map(project, clip, t)` smooths the path at plan time and gives `to_source`, the affine map from
the shown picture to the source, and never reads outside the source: what the level's largest zoom cannot hide
is corrected less. `SourcePlacement.stabilize` carries it, so `canvas_point` (overlays, Follow, reframe) sees
the steady picture. `Project::motion_covered(clip)` says whether a path covers what the clip shows.

`tracking::reframe::reframe(project, clip, scenes)` is pure: it makes a clip `fill` the canvas and bakes
`position` keys that keep the subject of each scene in view (dead zone, smoothing, clamped so the canvas stays
covered, a `Hold` key at every cut).

### 6.6 Frame effects (task 0780, design `retime-image-processing.md`)

`frame_fx.rs`: `VisualProps.frame_fx: FrameFx { interpolation: Off | Blend | Flow, motion_blur, denoise }`
(schema v24; the numbers are `0..=1`), for clips of video files; others keep and ignore it.
`placement::video_sampling` turns it into the media time and the `FrameWork` of one project frame (which source
frames, mixed how, shutter time). Plan, playback scheduler and the placement of stabilised clips share it.

### 6.7 Removed objects (task 0940, design `object-removal.md`)

`removal.rs`: `Project.object_removals: Vec<ObjectRemoval>` (schema v25). A removal belongs to a stretch of
a video (media time) and to its content (`source_hash`): `patch` is the project media with the new pixels,
`path` the place of that tile in the stored picture over time. `VisualProps.removals` names those a clip shows.
`Project::removals_of(clip)` gives the ones that apply (unknown ones and ones of other content are skipped),
`removals_for` also those that could be shown again, `is_patch` tells patches from the user's media.
`RemoveMedia` of the video takes its removals and patches along (and its revert restores them); a patch cannot
be removed on its own.
### 6.8 Cutout subject (task 0930, design `local-cutout.md` §3)

`cutout.rs`: `VisualProps.cutout: CutoutSubject` (schema v26) says what the **matte** of a clip shows, the
opacity picture per source frame that its effects read: `People` (the default) or
`Object { region, marks }`, a stored `TrackedRegion` of kind `object` and up to 32 brush marks
(`CutoutMark { at, keep }`, `at` in the region's box, `-1..=2` per axis), so they move with the object.
The mattes themselves are derived files and never in the project (ADR-0018).

- `Project::cutout_fits` is the invariant (`ValidationError::Cutout`): an object only on a clip of a video
  asset without a loop or on a freeze frame, with a region of the same media.
- Copies of a clip share the subject. Pasting attributes keeps the target's own. Where the region is gone
  (a paste after it was removed) or belongs to other media (`ReplaceClipMedia`) the subject becomes
  `People`.
- Background removal is not part of it: that is an instance of the effect package `cutout`
  (`effects::CUTOUT`). A package reads the matte when its `effect.json` has `"matte": { "history": 0..=6 }`
  (`EffectManifest.matte: Option<MatteSpec>`, `effect` packages only; `history` = earlier mattes, default 0).
- Such packages belong at the front of the stack, before anything distorts the picture:
  `EffectCatalog::leading_before(id)` names the packages a new instance goes behind and
  `AddEffect::after_leading` applies it when no index is given. `cutout` itself goes first.

A package with `"faces": true` (`EffectManifest.faces`, `effect` packages only; task 1040, design `face-retouch.md`) reads the
face points of the clip, which are derived files too. `leading_before` puts it behind `cutout` and the other face packages, with
`face-reshape` last of them. `"idle": [ids]` (`EffectManifest.idle`, any package) names float parameters: while all of them are 0
the engine leaves the package out.

Packages with a `matte` block: `cutout`, `person-outline`, `person-glow` and `person-trail`
([07](07-preview-and-render.md) §9.6). The analysis job is in [06](06-media-pipeline.md) §6.4.

### 6.9 YouTube texts (task 0990, design `mcp-server.md` §6.3)

`metadata.rs`: `Project.metadata: ProjectMetadata { title, description, hashtags, chapters }` (schema v27).
`patched(MetadataPatch)` is the only way in: it trims, drops `#`, spaces and repeats from hashtags, sorts
chapters and checks YouTube's limits; `validate` accepts only what it produces (`ValidationError::Metadata`).
A `Chapter { start, title }` is text, not a marker, and does not follow edits. `upload_text()` lays out the
description field; `issues(duration)` lists what YouTube would object to and never blocks an edit.

### 6.10 Larger pictures (task 0980, design `video-upscaling.md` §5)

`upscale.rs`: `Project.upscales: Vec<Upscale>` (schema v28, at most 64). An upscale belongs to a stretch of a video (media time) and to its
content (`source_hash`): `enhanced` is the project media with the picture, twice as wide and high, one frame per frame of the video.
`VisualProps.upscale` names the one a clip shows; it may name nothing. `Project::upscale_of(clip)` gives the one that applies,
`upscale_for` also one that could be shown again. `is_patch` is true for `enhanced`, so it is hidden from the user like a patch, and
`RemoveMedia` of the video takes both along.

## 7. Media assets

`crates/app-core/src/media.rs`:

```mermaid
erDiagram
  PROJECT ||--o{ MEDIA_ASSET : "imports"
  MEDIA_ASSET ||--|| FINGERPRINT : "content identity"
  MEDIA_ASSET ||--|| MEDIA_INFO : "probe result"
  MEDIA_INFO ||--o| VIDEO_STREAM_INFO : "video or still"
  MEDIA_INFO ||--o{ AUDIO_STREAM_INFO : "every decodable stream"
  VIDEO_STREAM_INFO ||--o| HDR_INFO : "HDR only"
  CLIP }o--o| MEDIA_ASSET : "ClipSource::Media"
```

| Part | Meaning |
|---|---|
| `kind` | `Video` (has duration, may have audio), `Audio` (audio streams only), `Image` (one frame, no duration) |
| `path.absolute`, `path.relative` | UTF-8, no `\\?\` prefix; `relative` is written on save when the media is on the project's drive ([04](04-persistence-and-lifecycle.md) §6) |
| `fingerprint.size`, `.modified`, `.hash` | content identity: BLAKE3 over size (LE u64) + first 1 MiB + last 1 MiB, truncated to 128 bits, 32 lowercase hex chars. The cache key and the relink match |
| `info.container`, `.origin` | FFmpeg demuxer short name; container time of media time zero. Media time `t` is container time `t + origin`, for every stream |
| `info.duration` | `None` for images, otherwise positive |
| `info.video` | size **before** rotation and pixel aspect, sample aspect, `rotation`, informational `frame_rate`, pixel format, `bit_depth`, `color`, optional `hdr` |
| `info.audio` | every decodable stream, default stream first, with codec, sample rate and channels |

`VideoStreamInfo::display_size()` is the upright size on screen (pixel aspect applied, rounded to an
even number, axes swapped for quarter turns). Thumbnails and the future render graph both use it, so
the media panel and the preview cannot disagree about the shape.

`hdr_transfer()` is one rule for the probe and for validation: a Dolby Vision profile 5 record
(`compatibility_id == 0`) is `DolbyVisionOnly` whatever the tags say; otherwise PQ/HLG tags decide;
otherwise the Dolby Vision base layer decides (1 or 6 → PQ, 4 → HLG, 2 → SDR).

## 8. Validation

`Project::validate` (`crates/app-core/src/validate.rs`) is the contract every load, every import and
every command result must satisfy. It returns the first violation, never repairs:

| Group | Variants |
|---|---|
| Identity and names | `DuplicateId`, `EmptyName` |
| Clip geometry | `ClipNotPositive`, `ClipNegativeStart`, `TimeOutOfRange`, `ClipsOutOfOrder`, `ClipsOverlap` |
| Track/clip fit | `ClipTrackMismatch`, `ClipMediaMissing`, `ClipMediaKind` (e.g. audio-only media on a video track) |
| Settings | `CanvasSize` (even, `16..=8192`), `FrameRateRange` (`1..=240`), `SampleRate` |
| Properties | `BadProperty` (first property name out of range), `BadBackground` |
| Text | `TextTooLong` (content over `MAX_TEXT_LEN`), `TextStyle { field }` (first style field out of range, also for disabled sub-styles), `CaptionWords` (word timings break §6.2), `TextSpans` (rich-text spans break §6.3) |
| Effects | `ClipEffects` (effects on a clip that cannot hold them, a bad `mix` or value), `DuplicateEffect` (an instance id used twice), `Lut` (duplicate LUT id, blank name, an instance naming an unknown LUT) |
| Transitions | `ClipTransition` (not on a video track, no adjacent next clip, a duration that is not positive, version 0, a non-finite value, or the halves into and out of a clip longer than the clip) |
| Shape | `Shape { field }` (first `ShapeStyle` field out of range, or neither fill nor stroke) |
| Media | `Media(MediaProblem)` - `DuplicateId`, `EmptyPath`, `InvalidHash`, `MissingVideo`, `UnexpectedVideo`, `MissingDuration`, `UnexpectedDuration`, `MissingFrameRate`, `MissingAudio`, `UnexpectedAudio`, `EmptySize`, `InvalidBitDepth`, `InvalidAudioStream`, `HdrMismatch`, `AnimatedWithoutVideo` |

Rules worth spelling out because they drive UI behaviour:

- `visual.is_some() == (kind != Audio)`, and an audio-track clip must have `audio`.
- A `Media` clip on a video track is allowed for video and image media; on an audio track only for
  media that actually has audio; a colour clip only on video, a text clip only on text and caption tracks (nothing else on a caption track),
  an adjustment clip only on an adjustment track (and nothing else there), a shape clip only on video.
- Images have no duration, no frame rate and no audio; audio media has no video stream.
- Media validation runs at import (`AddMedia`, `RelinkMedia`) and at load, so a project can never
  contain a half-probed asset.

## 9. Model vs what the UI receives

`ipc::types` (`src-tauri/src/ipc/types.rs`) defines **views**, not the model:

- `ProjectView` / `TrackView` / `ClipView` / `MediaView` carry what the UI draws. They add derived
  data the model should not store: project `duration`, each clip's `source_duration` for trim
  limits, each media's `used_by` count, session `status`, `preview_version` and `filmstrip` layout.
- They deliberately drop `schema_version`, fingerprints, file size and mtime: none of that is the
  UI's business (design `media-import.md` §4).
- `MediaView.filmstrip` is a layout description, not pixels; pixels come over `media://`
  ([06](06-media-pipeline.md)).
- `ClipView.effects` is `EffectInstanceView` (the instance plus `missing`: package not installed
  or older than the instance) and `ProjectView.luts` is `LutView { id, name, path, missing }`
  (`missing`: the file did not read or parse this session).
- `ClipView.transition` is `TransitionView` (the transition plus `missing`: package not installed,
  not a transition, newer than installed, or a value that no longer fits) and `ClipView.handles`
  is `Handles { before, after }` on video-track clips: the media beyond each edge in timeline
  flicks (`Clip::extend_room`), `MAX_IPC_FLICKS` for images, colour cards and freeze frames.

Anything the UI needs but the view lacks is a missing field in `types.rs`, not a reason to parse the
project JSON in TypeScript.

## Links

- [ADR-0002 — Project file format](../adr/0002-project-file-format.md): time, schema, invariants
- [03 — Edit model](03-edit-model.md): commands, gestures, timeline rules
- [04 — Persistence and lifecycle](04-persistence-and-lifecycle.md): migrations and the file on disk
- [05 — IPC contract](05-ipc-contract.md): every view type and stable key
- [06 — Media pipeline](06-media-pipeline.md): how the probe fills `MediaInfo`
- [compound-group-speed-curves design](../design/compound-group-speed-curves.md) (task 0640): groups, speed
  curves and compound clips
- [diagrams/020 — Timeline model](diagrams/020-timeline-model.md)
