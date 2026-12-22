# Design: clip groups, speed curves and compound clips

- **Status:** Proposed (task 0640). After implementation this file is a record, not a spec.
- **Date:** 2026-12-22
- **Features:** F2.91 (groups), F2.95 (speed curves), F2.90 (compound clips). None of them exists in the
  code today (searched `crates`, `src-tauri/src`, `ui/src` for compound, group id, speed curve, nested).
- **Builds on:** `timeline-editing.md` (§3.5 links, §3.7 followers), `clip-speed-audio.md` (§3.2 mapping,
  §5 playback), `render-graph.md`, `playback.md` §6-7, `effects.md` (§4 keyframes, transitions),
  `audio-basics.md`, `audio-polish.md`, `region-tracking.md`, ADR-0002, 0003, 0004, 0006.
- **ADR:** none. Every rule holds: edits are undoable commands, time is integer flicks, preview and export
  share `build_plan` + `Compositor` and `mix_block`, the output callback is untouched, no new dependency.

The three features are independent and land in this order: groups, speed curves, compounds.

## Decisions

| Topic | Decision | Rejected (why) |
|---|---|---|
| Group model | `Clip.group: Option<GroupId>`, next to `link` | A `Project.groups` table (second place to keep in sync); reusing `link` (a link also trims, splits and follows together and needs different tracks) |
| Group scope | Select, move, delete, cut, copy, duplicate, combine. Nothing else | Group trim/split/speed (surprising, that is what links are for); nested groups (no need) |
| Split of a grouped clip | The right halves of one group get **one new group** | Same group on both halves: "split, delete one half" would delete the whole group |
| Curve shape | Speed is **piecewise linear over timeline time**; source time is its exact integer integral | Bezier speed (no exact integral, needs `f64` tables); source-time keyframes (hard to keep monotone, speed jumps); many small constant-speed clips (breaks transitions, keyframes, undo) |
| Curve and trims | The clip shows a **window** (`offset`, `duration`) of an unchanged curve | Re-cutting the points on every split (rounds, so the halves drift) |
| Curve and constant speed | Exclusive: a curve sets `speed` to 100 %, `SetClipSpeed` removes the curve | Multiplying both (two controls for one thing) |
| Curved audio | Own `CurveStage`, driven by the integer map; constant speed keeps `atempo` | Changing `atempo` by runtime commands (varying latency, drift); always changing pitch (ignores `preserve_pitch`) |
| Compound storage | The nested timeline is **embedded in the clip's source** (a tree) | A shared `Project.compounds` table (cycle checks, garbage collection, one timeline with several parents, voice keys that clash); a pre-rendered file (a job, disk, stale on edit) |
| Duplicate, paste, split a compound | **Copies** the content; the copies are independent | Sharing (an edit in one place silently changes another) |
| Editing inside | `Document` has an **open path**. `project()`, `snapshot()` and `committed()` give the open timeline *as a `Project`*; `execute` wraps the command so it runs on that timeline | A timeline argument on ~90 IPC commands and every command struct; a second `Document` per compound (two histories) |
| Compound picture | Nested `RenderPlan` drawn to a canvas-size transparent texture, then an ordinary layer | Flattening nested layers into the parent (cannot apply effects, masks, transitions or opacity to the whole) |
| Compound sound | A virtual PCM source that runs the same mixer on the nested timeline | Flattening voices (speed, reverse and fades of the whole would need composing per voice) |

## 1. What the user gets

| Action | Input | Result | History |
|---|---|---|---|
| Group | Ctrl+G, clip menu | The selection (≥ 2 clips, any tracks) selects, moves, deletes and copies together | `groupClips` |
| Ungroup | Ctrl+Shift+G, clip menu | Clears it | `ungroupClips` |
| Speed curve | Inspector → Speed, tab **Curve**: 6 presets or drag points | Clip length follows the curve; later main clips ripple | `setSpeedCurve` (one per drag) |
| Remove curve | Tab **Constant**, or any constant preset | Constant speed | `setClipSpeed` |
| Combine | Alt+G, clip menu | One compound clip | `combineClips` |
| Open | Double-click, clip menu | The timeline shows the inside; breadcrumb `Main › Compound 1` | none (view state) |
| Go back | Breadcrumb | Parent timeline, same moment | none |
| Uncombine | Alt+Shift+G, clip menu | The clips are back on the timeline | `uncombineClip` |

**Out of scope:** nested groups, group trim, motion blur or optical-flow interpolation (0780), shared
compound content, compound templates, filmstrip and waveform on compound clips.

## 2. Groups

### 2.1 Model

```rust
id_type!(/// Clips that are selected, moved, deleted and copied together.
    GroupId);

pub struct Clip {
    // ...
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<GroupId>,
}

// timeline.rs
/// `ids` plus, to a fixed point, every clip sharing a link or a group with one of them.
pub fn expand_selection(project: &Project, ids: &[ClipId]) -> Result<Vec<ClipId>, CommandError>;
/// Clears groups with fewer than two clips. Called by `finish_tracks`.
pub fn normalize_groups(project: &mut Project);
```

`validate`: a group has ≥ 2 clips. Members may share a track. A clip is in one group at most.

### 2.2 Commands

```rust
pub struct GroupClips { clips: Vec<ClipId>, group: GroupId, previous: Option<Vec<Track>> }
pub struct UngroupClips { clips: Vec<ClipId>, previous: Option<Vec<Track>> }
```

- `GroupClips` expands `clips` with `expand_selection`, so grouping a grouped clip merges the groups.
  Fewer than two clips: `NothingToEdit`.
- `UngroupClips` clears the group of every listed clip's whole group. No grouped clip: `NothingToEdit`.
- Both fail with `TrackLocked` when a member is on a locked track.
- As built (B1): `RemoveTrack`, `RemoveClipsOfMedia` and `MergeCaptions` remove clips without `finish_tracks`, so they
  call `normalize_groups` themselves. `RemoveTrack` and `MergeCaptions` now normalise links too: before, they could
  leave a link of one clip, which made the saved file fail validation. The right half of `SplitCaption` is ungrouped.

### 2.3 What uses groups

| Operation | Rule |
|---|---|
| Move, delete, ripple delete, cut, copy, duplicate, combine | `expand_selection`. A member on a locked track: `TrackLocked` (copy and duplicate read locked tracks as today) |
| Trim, split, Q/W, speed, reverse, detach audio, properties | `expand_links` only, as today |
| Split | Right halves of one group share one new `GroupId` (an `IdPool`, like links). A lone right half ends ungrouped by normalisation; the left half stays in the group |
| Paste, duplicate | One fresh `GroupId` per copied group, fixed at construction (like `links` in `PasteClips`) |
| Link, unlink | Do not touch groups |
| Follow the main track (§3.7), ripple | Links only. Each unlinked member keeps following **its own** moment of the main track. A group is a hand-editing aid, not an attachment |
| `ReplaceClipMedia`, freeze frame, detach audio | The clip keeps its group; a new clip they create has none |

### 2.4 Moving a group

`MoveClips` keeps its rules. The vertical rule is unchanged: with members on other tracks the move is in time
only. One addition, for the magnetic main track, where a drop snaps to a clip boundary:

- Main members are taken out and inserted as one block, in time order (today's behaviour). Unselected clips
  between them stay behind, so a non-contiguous selection closes up.
- `main_deltas` gets a second map keyed by `GroupId`, holding the actual shift of the group's **first** main
  member. Every other member shifts by its link's delta, else its group's delta, else `effective` as today.
  So overlays keep their offset to the main block wherever it lands, also when the dragged clip is an overlay.
- As built (B1): a shift found this way is handed on through further links and groups to a fixed point, before
  `effective` applies. Otherwise a sound linked to a grouped overlay, itself in no group (e.g. detached later),
  would drift from it when the block snaps.
- A member that would start before 0 or overlap: `Overlap`, nothing changes.

### 2.5 UI

`selection.ts` `withLinked` becomes `withCompanions` (links and groups to a fixed point), used by click, press,
Ctrl/Shift, `D` and select forward/backward. Grouped clips get a small group badge. Trims stay per
clip. Clicking a member selects the whole group, so inspector edits apply to every member they fit; ungroup
to edit or move one alone.

## 3. Speed curves

### 3.1 Model

```rust
/// Speed over timeline time, linear between points. `points[0].at == 0`.
pub struct SpeedCurve {
    pub points: Vec<SpeedPoint>,   // 2..=16, `at` strictly increasing
    /// Curve time shown at the clip's start (moves with splits and start trims; may be negative).
    pub offset: Time,
}
pub struct SpeedPoint { pub at: Time, pub speed: Speed }   // speed 10..=1000 %

pub enum ClipSource {
    Media {
        media: MediaId, source_in: Time, speed: Speed, reverse: bool, loop_len: Option<Time>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        curve: Option<SpeedCurve>,
    },
    // ...
}
```

`validate`: with a curve, `speed == 100`, `loop_len` is `None`, the media is not an image, point count and
speeds are in range, every time is within ±2^53. The clip's used range is checked with `source_end` as today.

### 3.2 The mapping

All in `Clip` (`model.rs`), still the only place that maps time. For curve time `u` in segment `i`
(`h = at[i+1] − at[i]`, `w = u − at[i]`, `p` in percent):

```text
A(i) = Σ_{j<i} (p[j] + p[j+1]) · h[j]                       // i128, exact
S(u) = floor( (A·h + 2·h·p[i]·w + (p[i+1] − p[i])·w²) / (200·h) )
u < 0:        S(u) = floor(p[0]·u / 100)
u > at[last]: S(u) = floor((A(last) + 2·p[last]·(u − at[last])) / 200)
```

One floor of an exact rational: no accumulation, no `f64`, monotone. The largest term is below 2^120, so `i128` holds.
With `K(o) = S(offset + o) − S(offset)`, `a = source_in`, `d = duration`:

| Function | With a curve |
|---|---|
| `source_end` | `E = a + K(d − 1) + 1` |
| `source_time`, `content_at` | forward `a + K(o)`; reverse `E − 1 − K(o)` |
| `handle_sample_time` | the same formula with `o` outside `0..d` (the end speed holds), then today's clamp |
| part starting at `x`, lasting `n` | `offset' = offset + x`; forward `a' = a + K(x)`; reverse `a' = E − 1 − K(x + n − 1)` |
| `offset_of_content` | first `o` in `0..=d` with `K(o) ≥` the content distance (bisection over the monotone `K`) |
| `extend_room` | largest extension whose range stays in `0..media_len` (bisection) |

Because `K` telescopes, both halves of a split give **bit-identical** source times to the unsplit clip, forward
and reversed.

Code shape: a private `Mapping { source_in, speed, reverse, loop_len, curve }` borrowed from the source, with
`k(o)`, `span(d)`, `inverse(content)`; the existing methods call it, so compounds (§4) reuse it.
`sub_source_in` + `set_source_in` are replaced by one `Clip::sub_source(offset, duration) -> ClipSource`
(call sites: `split_clip`, both edges of `TrimClip`, Q/W, the scheduler test helper), so no caller can move
`source_in` and forget the curve offset. New: `Clip::speed_at(t) -> Speed` (rounded, for pacing only).
`Clip::speed()` keeps meaning "constant speed"; its callers are listed in the phases.

Other code that must see the curve: the key of `timeline::main_changed` (add `curve`), `scheduler::continues`
(use the distance the mapping covers in two frames instead of `speed × 2 frames`),
`object_tracking::covered` (use `offset_of_content`) and its sampling step (use the curve's lowest speed).

### 3.3 Command

```rust
pub enum SpeedCurvePreset { Montage, Hero, Bullet, JumpCut, FlashIn, FlashOut }   // camelCase on the wire
/// `x`: position in the clip, 0..=10_000. `speed`: percent, 10..=1000.
pub struct CurvePoint { pub x: u16, pub speed: Speed }
pub enum SpeedCurveChoice {                                                      // tag = "kind"
    Preset { preset: SpeedCurvePreset },
    Custom { points: Vec<CurvePoint> },  // 2..=16; first x = 0, last x = 10_000, steps ≥ 100
}
pub struct SetSpeedCurve { clips: Vec<ClipId>, choice: SpeedCurveChoice, /* ids, previous */ }
```

`SetSpeedCurve` has the targets, ripple, follow, overlap and one-frame rules of `SetClipSpeed`, and shares its
code (`retimed` takes the new timing). Per target:

1. `L` = the used source span (`source_end − source_in`). Start and `L` stay, like a constant speed change.
2. First guess `D = floor(L · 100 / mean)`, `mean` = the trapezoid mean of the points.
3. Points at `round(x · D / 10_000)`, `offset = 0`. While the span exceeds `L`, shorten `D` by
   `max(1, ceil(excess · 100 / last speed))` and rebuild. The unused rest is far below one audio sample.
4. Reversed: `source_in` moves so the top of the range (the first frame shown) stays.
5. `D` under one project frame: `InvalidValue`.

Linked picture and sound have equal spans, so they get equal curves and stay in step to the flick.

**Keyframes and clip markers** follow their content: when the old or the new timing is a curve, each time `t` maps to
`new.offset_of_content(old.content_at(t))`, with the collision rule of `scale_times`. Constant to constant
keeps `scale_keyframes` (and today's marker behaviour).

**Presets** (data in Rust, exported as the constant `SPEED_CURVE_PRESETS` so the UI draws the same shapes), `x:speed`:

| Preset | Points |
|---|---|
| `montage` | 0:80, 2500:350, 5000:60, 7500:350, 10000:80 |
| `hero` | 0:300, 3500:300, 4500:40, 6500:40, 7500:300, 10000:300 |
| `bullet` | 0:350, 4000:350, 4500:25, 5500:25, 6000:350, 10000:350 |
| `jumpCut` | 0:100, 4600:100, 5000:600, 5400:100, 10000:100 |
| `flashIn` | 0:500, 3000:300, 6000:100, 10000:100 |
| `flashOut` | 0:100, 4000:100, 7000:300, 10000:500 |

As built (B2): the last flick of a clip shows one flick of source, not `speed` of them, so the used range ends up to
10 flicks early; with rule 3 less than 200 flicks stay unused. Re-applying the curve a clip already has is therefore
recognised by rebuilding it for the current duration, and records nothing.

### 3.4 Interactions

| With | Behaviour |
|---|---|
| Split, trim, Q/W | The window moves over the same curve. Extending past the curve's end holds the end speed |
| Editing the curve of a trimmed or split clip | The editor gets the visible window (edge speeds evaluated, points closer than 1 % to a neighbour dropped) and commits a new curve with `offset = 0` |
| Reverse | The speed shape stays in timeline time; the picture and sound run backwards |
| `SetClipSpeed` | Removes the curve; `D = floor(L · 100 / speed)` |
| Freeze frame | Unchanged: split plus a still at `frame_sample_time` |
| Transitions | Handles continue at the end speed |
| Replace media | Keeps the curve for video and audio (as `speed` is kept), drops it for images |
| Tracked regions, face blur | Stored in media time, mapped through `source_time`, so they stay on the object |
| Captions over the clip | Follow their moment, as after a speed change today |
| Captions generated later | Transcribe the mixed sound, so their times are right |

### 3.5 Picture

Each project frame samples `source_time` at the frame centre, with sample and hold, exactly as today: no
frame blending, so slow parts repeat frames and fast parts skip them. Export uses `FetchPolicy::Exact`
and the same integer map, so preview and export choose the same source frame.

`Pace::of(clip)` becomes `Pace::of(clip, t)` with `speed_at(t)`. Steering is unchanged: in the preview the part of a
curve above 4× decodes keyframes only and returns to every frame below it. The lookahead primes the first sample
time through the mapping. Lookahead time stays 1.5 s of timeline.

### 3.6 Sound

`Voice` gets `curve: Option<CurveVoice<'a>>` (the curve, the curve time of the first frame, and the clip's source
anchor). `AudioPace` and `TimeStage` stay as they are for constant speeds.

`PacedVoice.stage` becomes an enum: `Constant(TimeStage)` or `Curve(CurveStage)`. `CurveStage` pulls the source in
playing order (reversed clips through `ReverseWindows`, so its input always ascends) into a preallocated ring:

- For output frame `j` it computes the source position from the integer map, never by adding steps. The
  position relative to the ring start is then converted to a fractional sample. **There is nothing to drift.**
- `preserve_pitch` off: windowed-sinc resampling at that position (16 zero crossings, cutoff `min(1, 1/speed)`).
  Sample exact.
- `preserve_pitch` on: overlap-add with 40 ms grains, 50 % overlap. Each grain's nominal position comes from the
  map; a correlation search of ±8 ms picks the best join. The error is at most 8 ms per grain and never adds up.
- The gain falls from 1 at 3.5× to 0 at 4× instantaneous speed, matching the constant-speed mute above 4×.

The mixer skips nothing for curved voices and keeps asking for `source_time(t)`; a read continues a voice when the
clip, the curve and the timeline position continue (tolerance 2 ms, as today), else it re-anchors. Everything runs on
the feeder or export thread; the output callback does not change. Scrub grains stay 1× forward.

As built (B3):

- The grain **centre** is mapped, not its start, so the 40 ms window does not shift sounds.
- The correlation gets a cost of 35 % at the largest shift. Without it the source's own continuation wins at speeds
  far from 1× and the shift adds to the spread inside a grain: bursts were up to 14 ms off. With it they stay within 5 ms.
- A reversed voice plays source sample `i` when the map enters its span from above, as reversed clips at 1× do.
- Scrub grains are silent where the curve is faster than 4×, like constant speeds.

### 3.7 View and drawing

The UI must not repeat the mapping. `ClipView` gets:

```rust
pub struct SpeedCurveView {
    pub points: Vec<CurvePoint>,        // the visible window, for the editor
    pub map: Vec<CurveMapPoint>,        // { offset: Time, source: Time }: 8 per segment, both ends included
}
// ClipView
pub speed_curve: Option<SpeedCurveView>,
```

`clipVisuals.ts` draws filmstrip and waveform by linear interpolation in `map` (binary search per column, no
allocation). It is for drawing only. The clip badge is a curve sign instead of "2×".

## 4. Compound clips

### 4.1 Model

```rust
pub struct Timeline {
    pub tracks: Vec<Track>,
    pub main_track: TrackId,
    pub magnetic: bool,
    pub markers: Vec<Marker>,
}

pub enum ClipSource {
    // ...
    Compound {
        timeline: Box<Timeline>,
        source_in: Time,
        speed: Speed,
        reverse: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        curve: Option<SpeedCurve>,
    },
}
pub const MAX_COMPOUND_DEPTH: usize = 4;

/// The timeline part of a project or of a compound, for the plan, the mixer and the scheduler.
#[derive(Clone, Copy)]
pub struct TimelineRef<'a> { pub tracks: &'a [Track], pub main_track: TrackId }
```

- `Project` keeps its flat fields, so the file layout of existing projects does not change. Media, LUTs, tracked
  regions, settings, background and master volume/limiter belong to the project only.
- **Cycles cannot exist**: a timeline is owned by its clip. Depth over 4 fails validation (`CompoundTooDeep`), which
  also covers pasting a compound into itself (it pastes a copy).
- A compound clip sits on a **video** track and always has `visual` and `audio` props, so sound added
  inside later is heard.
- Content length = end of the last nested clip. The mapping of §3.2 applies with nested time as source time. Trims
  clamp to `0..=content length`. A range that reaches past the content is valid: that part is empty and silent.
- `validate` recurses. Project, track, clip, effect and marker ids are unique in the whole tree; links and
  groups are checked per timeline.
- `Project::all_clips()` walks the tree. It replaces `clips()` where the question is about the project:
  `media_users`, the media panel's `usedBy`, unused media, `check_media` and `offline_media` in export.
- `Clip::renew_nested_ids()` re-derives every nested track, clip, effect, marker, link and group id from
  (new clip id, old id), the way `derive_instance_id` does. `renew_effect_ids` calls it, so paste, duplicate and split all get
  it, and redo gives the same ids.

### 4.2 Editing inside: the open path

```rust
impl Document {
    /// Clip ids from the root to the open compound; empty = the main timeline.
    pub fn open_path(&self) -> &[ClipId];
    pub fn set_open_path(&mut self, path: Vec<ClipId>) -> Result<bool, CommandError>;
    /// Runs `f` with another open path (jobs), then restores the user's.
    pub fn at_path<T>(&mut self, path: &[ClipId], f: impl FnOnce(&mut Self) -> Result<T, CommandError>)
        -> Result<T, CommandError>;

    // The open timeline as a Project (unchanged names, so no handler changes):
    pub fn project(&self) -> &Project;
    pub fn snapshot(&self) -> Arc<Project>;
    pub fn committed(&self) -> Arc<Project>;
    // The whole project:
    pub fn root(&self) -> &Project;
    pub fn root_snapshot(&self) -> Arc<Project>;
    pub fn root_committed(&self) -> Arc<Project>;
}

pub enum CommandScope { Timeline, Project }
trait Command { fn scope(&self) -> CommandScope { CommandScope::Timeline } /* ... */ }
```

The view is the root project with `tracks`, `main_track`, `magnetic` and `markers` replaced by the nested ones. With
an empty path it is **the same `Arc`** as the root: projects without compounds pay nothing.

`execute` and the gesture calls wrap a `Timeline`-scope command when the path is not empty:

```rust
struct InTimeline { path: Vec<ClipId>, inner: Box<dyn Command>, before_fit: Option<Vec<Track>> }
```

1. Swap the nested timeline's four fields into the project (level by level), run `inner.apply` unchanged, swap back.
   The swap back happens on errors too.
2. If the content length changed, fit the parents (§4.3), saving the root tracks first.
3. Validate the root.

`revert` restores `before_fit`, then runs `inner.revert` in the same swapped state. `label` is the inner one,
so gestures and history texts work.

`CommandScope::Project` applies only to `RemoveMedia` and `RemoveClipsOfMedia`; `Batch` is `Project` when any child is.
Commands that only touch project fields (add or relink media, settings, LUTs, background, master, tracked regions)
work through the wrapper as they are. `RemoveClipsOfMedia` recurses: innermost timelines first, its current
per-timeline logic on each, then the fit; a locked nested track fails it with `TrackLocked`.

Each history entry stores the path it was made at. **Undo, redo and jump open that entry's timeline** (its longest prefix that
still exists), so the user sees what changed; `Project`-scope entries leave the path alone. The path is session state: not saved, not an
edit, not dirty. A new document starts at the root.

As built (B5):

- `RelinkMedia` is `CommandScope::Project` too, like the two above.
- Marker ids stay unique per list, not in the whole tree: existing files hold pasted clips whose markers share ids, and
  a wider check would refuse to load them. The other ids are unique in the whole tree.
- `at_path` cancels a gesture its closure leaves open. It fails while the user's gesture is open, so jobs wait as before.

### 4.3 When the inside changes length

For each ancestor, innermost first:

- If the clip's range ended at the old content end, it ends at the new one: `D` = the longest duration whose range
  fits `new length − source_in`, start kept. If less than one frame would remain, the clip stays as it is.
- Otherwise only the empty tail changes; the clip stays as it is.
- On a magnetic main track later clips ripple and overlays follow (`repack_main`, `follow_main`). Elsewhere growth stops at the next clip.
- If the clip's length did not change, stop.

It is part of the same undo step, and it runs on every gesture update, from the gesture's base.

As built (B5): "ended at the old content end" is judged to within one frame, because durations round with a speed. A
compound on a locked track keeps its length.

### 4.4 Combine and uncombine

```rust
pub struct CombineClips { clips: Vec<ClipId>, name: String, clip: ClipId, /* ids, previous */ }
pub struct UncombineClip { clip: ClipId, /* ids, previous */ }
```

**Combine**

1. Expand links and groups. A locked member: `TrackLocked`. No clip that draws: `NotCombinable` (use a group for sounds).
2. Range = earliest start to latest end. Clips move (ids kept) onto nested copies of their tracks: same order, kind,
   name, volume, mute and hidden, fresh track ids, times minus the range start.
3. Nested main track: the copy of the main track if a main clip is selected; else the lowest selected video track if
   nothing selected lies below it; else a new empty one.
4. Destination: **main track** if a main clip is selected. The selected main clips must be neighbours, else
   `NotCombinable`. Otherwise the lowest selected video track if the range is free there, else a new one at that place.
5. On the main track the compound first replaces exactly the span of the main clips, so nothing moves. If overlays stick out,
   its edges are then extended to the full range and later clips ripple and follow. On a non-magnetic main
   track the extension must be free (`Overlap`).
6. The transition after the last selected main clip moves to the compound; the one before it stays.

Because the nested tracks are drawn in the same order, the picture is the same as before, except that unselected clips that lay *between* the
selected layers now lie above or below all of them, and blend modes and adjustment clips act only inside.

**Uncombine** needs the clip at 1× forward without a curve, else `CompoundRetimed`. Nested clips are trimmed to the
clip's window and put back at their absolute times. If the compound is on the main track, nested main clips take its place (if
the nested main track is empty, the lowest nested video track with clips does; none: `NotCombinable`); the main track then repacks and overlays follow. Other clips go to
a free unlocked track of the same kind and name, else a new track, keeping their order. **The compound's own
transform, effects, volume, fades and animations are dropped.**

As built (B5):

- The nested timeline is magnetic only when the parent is **and** its main clips are contiguous from 0.
- The nested copy of the track the compound stays on gets volume 1, unmuted and shown, because the outer track still applies its
  own. Off the main track, a muted, hidden or not 100 % track with other tracks taking part leads to a new track instead. On the main
  track that is not possible, so there the other combined tracks also go through the main track's volume and mute.
- On a magnetic main track uncombine is the exact reverse of combine: the compound first shrinks to the span of the clips that
  take its place (the rest moves back), then those clips replace it, then gaps between them close.
- Clips that would start before 0 after an uncombine move later together. Tracks left empty by either command are removed.
- Uncombine also drops the compound's clip markers and the markers of its timeline. Its transition goes to the last clip in
  its place.

### 4.5 What works on a compound clip

| Works like a normal clip | Refused in this version |
|---|---|
| Move, trim, split, copy, group, link, markers, colour, name | Freeze frame (`InsertFreezeFrame` skips it) |
| Transform, crop, fit, flip, opacity, blend, split layouts | Detach audio |
| Filters, adjust, LUT, effects, masks, chroma key, animations, transitions | Replace media |
| Volume, fades, pan, channels, keyframes | Object tracking and face blur with the compound as the source |
| Constant speed, reverse, curves, preserve pitch | Uncombine while retimed; combining only sounds |
| | Auto adjust (skipped) |

Open the compound to do the refused things on the clips inside. Following a tracked object is possible inside it.

As built (B5): on a compound, `InsertFreezeFrame` and `ReplaceClipMedia` fail with `PropertyNotApplicable`; `DetachAudio` skips it.

### 4.6 Rendering

- `build_plan_options` works on a `TimelineRef`; the public function passes the root of the project it is given.
- New content: `LayerContent::Compound(Box<RenderPlan>)`. The nested plan has the same canvas and render size, a transparent
  background, the same catalog and `bypass_looks`.
- Nested time for project frame `[t, t + f)` is the **start of the content it covers**:
  `min(source_time(t), source_time(t + f − 1))`. The nested plan then samples at its own frame centre. At 1× every nested
  layer gets exactly the sample time it had before combining; reversed, the mirrored frame. `build_plan`'s snapping to the frame
  grid applies to the root time only. At the clip's last frame the second term uses the clip's last flick; in a transition handle
  the mapping continues past the edge, never below 0, and past the content the compound is empty.
- Nested video pace = outer × inner speed (clamped), direction = outer xor inner; a freeze stays `Still`.
- **Compositor:** one child `Compositor` per depth, created when the first compound is drawn. During the parent's `fetch` it
  fetches and draws the nested plan into a render-size `CANVAS_FORMAT` texture and **submits its own encoder**, because
  uniform buffers are written once per submission. The parent then treats the texture as a premultiplied source of canvas
  size (`Resolved::Nested`, `Bind::Nested`), so effects, masks, crop, blend, blur background and transitions need no change.
- Only the root `fetch` calls `FrameProvider::begin_frame`, so nested layers and outer layers get separate readers.
- Missing and stale counts add up into the outcome; `KeepCanvas` therefore covers nested layers. `LayerKey::Nested(u64)`
  counts child draws, so an unchanged compound is not drawn again.
- Blend modes inside act on a transparent backdrop; `blend.wgsl` already weights by the backdrop's alpha (a golden test pins it).
- The scheduler recurses into compounds playing forward, mapping the lookahead window in and `starts` out.
- Preview layout and hit testing see the outer clip only.

A compound scaled above 100 % is enlarged from canvas resolution. Accepted.

As built (B6):
- In a transition handle the mapping does not continue past the edge: the compound holds its first or last frame
  (`Clip::nested_frame_time`), as an exhausted media handle does. Past the content there is nothing to show.
- The child compositors share the parent's pipelines, so the first draw of a compound only makes textures and buffers.
- The preview's before/after split submits its first composite before it records the second, with or without a compound:
  both write the same uniforms and compound textures.
- A blurred canvas background uses the whole picture of a compound on the main track.
- Blend modes and adjustment clips inside a compound act on what is inside only.

### 4.7 Sound

`Voice.media` becomes `source: VoiceSource<'a>`: `Media(&MediaAsset)` or `Compound(TimelineRef<'a>)`. `mix()` works on a
`TimelineRef` and applies the master volume only at the root.

In `reader.rs` a small trait (`seek`, `read`, `prime`, `position`, `sample_rate`) is implemented by `AudioReader` and by
`NestedReader { sources: Box<AudioSources>, position: Time }`, which runs `mix` over the nested timeline. Its current
`TimelineRef` is passed with each read, because the project can change between blocks. Compound voices
are always `PacedVoice`s keyed by the clip, so constant speed, curves and reverse work on top without new code. Channel mode, volume, fades and
pan of the compound then apply as for any voice. Track mute and volume inside apply inside.

There is no limiter inside. Export, loudness and the speech mixdown use the same path. Nothing touches the output callback.
Each nesting level costs one 8 KB stack block, which depth 4 allows.

As built (B7): the reader is an enum (`VoiceReader`), not a trait. A compound's voice is never taken over by another compound,
because nothing says that two of them hold the same; its reader mixes a short stretch ahead after a seek. The limit of 16
readers holds per nesting level.

### 4.8 Shell

| Uses the open timeline (`snapshot()`) | Uses the whole project (`root_*`) |
|---|---|
| `ProjectState`, preview, playback, scrub, snapping, waveforms, clipboard, captions, subtitles, MCP edits | Save, autosave, recovery, cover, `checkExport`, `startExport`, `measureLoudness`, MCP `export_video` |

The media list is identical in both, so import, relink, media status and `media://` need no change.

- **Playhead.** Opening pauses, moves the playhead to the nested moment under it (0 if it is outside the clip). Going back
  maps it out with `offset_of_content`. When undo changes the path, the playhead is clamped to the new duration.
- **Jobs** that edit clips (captions, face blur, object tracking, voiceover) record the path at start and finish in `at_path`.
  If that compound is gone they end like a job whose project was replaced.
- **Export** always covers the whole project. The UI leaves the compound before it opens the export dialog, so range, cover and
  still times are main-timeline times.
- **Open gesture:** `openCompound` fails with `GestureInProgress` (`invalidEdit`), as `execute` does.

As built (B8):
- The playhead mapping is `Project::playhead_between`. Going back lands on the frame of the clip that covers the moment, and on
  its first or last frame when the clip does not show that moment.
- When undo, redo or a jump changes the path, playback also pauses. Opening a compound ends a source preview.
- `MediaView.usedBy` counts the clips of the whole project, not of the open timeline.
- The offline check of `checkExport` and of the export itself is `Project::media_in(range)`: only media that the exported range
  reaches, through the trimmed and retimed window of each compound. The engine used to check the whole project.
- `checkExport`, `startExport` and MCP `export_video` share `check_session` / `start_session`, which take the root.
- A voiceover whose compound is gone fails its job; the recorded file stays on disk.

```mermaid
sequenceDiagram
  participant UI
  participant State as AppState
  participant Doc as Document
  participant Engine
  UI->>State: openCompound([clip])
  State->>Doc: set_open_path
  State->>Engine: publish view, pause, seek nested time
  State-->>UI: project-changed (nested tracks, openCompounds)
  UI->>State: trimClip(nestedClip, ...)
  State->>Doc: edit(phase, TrimClip)
  Doc->>Doc: InTimeline: swap in, apply, swap back, fit parents, validate root
  State->>Engine: publish view
  State-->>UI: project-changed
  UI->>State: startExport
  State->>Engine: root_snapshot
```

## 5. IPC

New commands (all return `Result<_, IpcError>`):

```rust
group_clips(clips: Vec<ClipId>)
ungroup_clips(clips: Vec<ClipId>)
set_speed_curve(clips: Vec<ClipId>, curve: SpeedCurveChoice, phase: EditPhase)   // gesture
combine_clips(clips: Vec<ClipId>, name: String) -> ClipId   // the UI sends the localised name
uncombine_clip(clip: ClipId) -> Vec<ClipId>                 // the clips put back
open_compound(path: Vec<ClipId>)                            // absolute path; [] = main timeline; no history entry
```

- `HistoryLabel`: `groupClips`, `ungroupClips`, `setSpeedCurve`, `combineClips`, `uncombineClip`.
- `CommandError::{NotCombinable, CompoundRetimed}` and the new `ValidationError`s map to `invalidEdit`. No new error kind.
- `ClipView`: `group: Option<GroupId>`, `speed_curve`, and `source: ClipSourceView`, a view enum with the variants and
  field names of `ClipSource` minus the raw curve, plus
  `compound { sourceIn, speed, reverse, contentDuration, clipCount }`. Export it under the TypeScript name `ClipSource` if
  specta's rename allows, so UI imports stay. The nested timeline is never sent with its parent.
- `ClipView.sourceDuration` and `handles` use the content length for compounds.
- `ProjectView.open_compounds: Vec<CompoundCrumb { clip: ClipId, name: String }>`, outermost first.
- `open_compound` raises the revision and emits `project-changed`.
- Constant `SPEED_CURVE_PRESETS`. No new events.

**MCP.** Tools work on the open timeline. `get_project_summary` adds `openCompounds` and per clip `groupId`, `speedCurve` and kind `compound`.
`set_clip_speed` gets an optional `curvePreset`. Its description already promises `reverse` and an optional
`speedPercent`, but the handler ignores the first and requires the second: fix both there. No new tools.
As built (B4): at least one of `speedPercent`, `curvePreset` and `reverse`; the first two exclude each other; one undo step. `speedCurve` holds the
points of the visible window.

## 6. Project file

One version step per format change, so each phase can be released alone. Each step only sets the version (new
fields are omitted when absent, like `tracked_regions_step`); the bump makes older apps refuse the file instead of
losing data.

| Step | Adds | Fixture |
|---|---|---|
| v17 → v18 | `Clip.group` | `project-v18.json`: a group over two tracks, one member linked |
| v18 → v19 | `Media.curve` | `project-v19.json`: a curved and a split, reversed curved clip with linked sound |
| v19 → v20 | `ClipSource::Compound` | `project-v20.json`: a compound with a nested compound, a curve on the outer one |

If another task takes a number first, renumber.

## 7. Edge cases

| Case | Result |
|---|---|
| Curve on images, looping stickers, freeze, text, colour | Skipped, like constant speed; only those selected: `PropertyNotApplicable` |
| Curve would overlap the next clip off the magnetic track | `Overlap`; a drag keeps the last valid state |
| Compound emptied inside | Stays, shows nothing; can be deleted |
| Open compound deleted by a jump in history | The path falls back to the nearest existing parent |
| Media used only inside a compound | Counts as used; removal asks first and removes it there too |
| Offline media inside | Stripes inside the compound; export names the file |
| Paste into an open compound over the depth limit | `invalidEdit`, nothing changes |
| Project settings changed while open | Apply to the whole project |

## 8. Performance

- Projects using none of this: no extra plan, pass, allocation or project clone. Check the existing ignored
  `tests/playback_hw.rs` numbers before and after phases B2 and B6.
- 1080p30, three tracks, one with a `hero` curve on 1080p H.264: no dropped frames on the Iris Xe in the parts up to 4×.
- One compound of two 1080p clips with one effect: no dropped frames on the Iris Xe. Cost: one render-size
  `Rgba16Float` texture and one more submission per visible compound.
  Measured (B8, Iris Xe, 20 s): 0 dropped frames; a vsync step takes 2.6-2.8 ms on average with the compound, 2.0 ms without.
  The first frame of a compound takes 11-14 ms, later ones about 4 ms.
- `mix_block` with one pitch-preserving curved voice: under 10 % of the block time in a release build.

## 9. Tests

| Area | Tests |
|---|---|
| `app-core` groups | Expansion with mixed links and groups; split then delete one half; paste ids; magnetic move keeps overlay offsets from both anchors; undo/redo; `sequence_tests` gain group commands |
| `app-core` curves (proptest) | `S` monotone, equals a constant speed when all points are equal, matches a big-integer reference; split and trim leave `source_time` bit-identical, forward and reversed; `offset_of_content(content_at(t)) ≤ t` and maps to the same content; range within media; presets valid; keyframes stay on content |
| `app-core` compounds | Combine + uncombine restores the times and order of clips on their tracks; every command of `sequence_tests` run in an open compound, undo restores the root bit for bit; length fit on both track kinds; gestures; `RemoveMedia` in a nested timeline; depth; id uniqueness after duplicate; redo ids stable |
| Engine, picture | Plan: sample times of a combined scene equal the uncombined ones at 1×; goldens: combined equals uncombined (within 1/255), compound with effect + mask + transition, nested blend over transparency, reversed and curved compound; offline equals preview; curved clip export picks the frames computed by the integer map |
| Engine, sound | Click track through a curve: every click within 1 sample (pitch off) or 8 ms (on), after 10 minutes as after 1 s; sine keeps its pitch; block-size independence; mute ramp at 4×; compound mix equals the direct mix at 1×; the existing no-allocation test of `mix_block` |
| `src-tauri` | Export, save and loudness use the root while a compound is open; captions started inside land inside after leaving; bindings |
| UI (Vitest) | `withCompanions`, curve editor maths, `map` interpolation, breadcrumb, action enablement |
| e2e | `20-groups-compounds-curves.spec.ts`: group and move; preset, undo; combine, open, trim inside, go back, export; uses `CUTFRAME_TEST_MEDIA` |

## 10. Implementation phases

Each is one commit with green `pnpm check`, updates the matching `docs/architecture/` pages and, after IPC changes, commits `bindings.ts`.

**B1. Groups (backend).** `model.rs`, `timeline.rs`, `validate.rs`, `serialization.rs` (v18), `command/linking.rs` (group commands),
`arrange.rs`, `cut.rs`, `clipboard.rs`; IPC `group_clips`, `ungroup_clips`, `ClipView.group`, MCP `groupId`.

**F1. Groups (frontend).** `selection.ts`, `linking.ts`, `menus.ts`, `ClipContextMenu.tsx`, `renderer.ts` (badge), `editor/actions.ts`, i18n en + pl.

**B2. Curve model and picture (backend).** `time.rs` or a new `speed_curve.rs`, `model.rs` (`Mapping`, `sub_source`, `speed_at`),
`timeline.rs`, `command/{speed,cut,arrange,clips}.rs`, `validate.rs`, `serialization.rs` (v19), `render/{frames,plan}.rs`,
`playback/scheduler.rs`, `object_tracking.rs`; `ClipSourceView` in `ipc/types.rs` with the UI type rename if needed. No IPC command yet, so no curve can be made
while its sound is missing.

**B3. Curve sound (backend).** `audio/stretch.rs` or a new `audio/curve.rs`, `audio/{mix,reader}.rs`.

**B4. Curve IPC (backend).** `set_speed_curve`, `SPEED_CURVE_PRESETS`, `SpeedCurveView`, MCP `set_clip_speed`.

**F2. Curve editor (frontend).** `SpeedSection.tsx` (Constant / Curve tabs), new `SpeedCurveEditor.tsx` (canvas; drag, double-click adds, Delete
removes, the playhead shown), `sliderGesture` phases, `clipVisuals.ts`, `retime.ts`, i18n. It is in the inspector, so nothing covers the preview.

**B5. Compound model (backend).** `model.rs` (`Timeline`, `TimelineRef`, `all_clips`), `validate.rs`, `serialization.rs` (v20),
`document.rs` (path, view, entries), new `command/compound.rs` (`InTimeline`, fit, combine, uncombine), `command.rs` (scope, `Batch`),
`clips.rs`, `freeze.rs`, `linking.rs`. Plan and mixer skip compounds; no IPC yet. `ClipSourceView::Compound` comes here (enum matches).

**B6. Compound picture (backend).** `render/{plan,compositor,frames,offline}.rs`, `playback/scheduler.rs`; goldens.

**B7. Compound sound (backend).** `audio/{mix,reader}.rs`, `speech.rs`, `loudness.rs` (signatures).

**B8. Compound shell (backend).** `state.rs` (root vs open, playhead), `ipc/{commands,types}.rs`, `jobs.rs`, `captions.rs`, `face_blur.rs`,
`object_tracking.rs`, `recorder.rs`, `export/mod.rs`, `engine/export/run.rs` (`check_media`), `mcp/handlers.rs`.

**F3. Compound UI (frontend).** New `timeline/CompoundBreadcrumb.tsx`, `Timeline.tsx` (double-click after the volume-line and transition checks; per-path scroll and
zoom; clear the selection on a path change), `renderer.ts`, `menus.ts`, `actions.ts`, `inspector/sections.ts`, the export action, i18n.

**F4. End to end.** The e2e spec, then a check in `pnpm dev` with the test media, and the catalog rows (orchestrator).

Order: B1, F1, B2, B3, B4, F2, B5, B6, B7, B8, F3, F4.

## 11. Risks

1. **B5** is the largest change: every edit made in an open compound goes through the swap. The `sequence_tests` run inside a compound is the gate; do
   not start B6 without it.
2. **`CurveStage`** with preserved pitch is our own signal processing. If fast music sounds bad, tune the grain and search sizes; timing
   cannot break, because positions come from the map.
3. **A child compositor** needs its own pipelines: the first compound shown may cause one hitch. Measure in B6; if visible, share the
   pipelines.
4. **Readers:** a compound of many clips shares the limit of 8 video readers with the rest of the timeline, as the same clips do uncombined.
