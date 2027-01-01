# 03 — Edit model

> **Audience:** `backend` and `frontend`. How a user action becomes a validated, undoable change:
> the command trait, the `Document` that owns history and gestures, and the timeline rules every
> edit preserves.

---

## 1. One way to change a project

```mermaid
flowchart LR
  ui["UI action or pointer gesture"] -->|"invoke command"| handler["IPC handler"]
  handler --> edit["AppState::edit: short document lock"]
  edit --> doc["Document"]
  doc -->|"clone project"| draft["draft Project"]
  draft --> cmd["Command::apply"]
  cmd -->|"Ok"| swap["swap draft in, record history entry"]
  cmd -->|"Err"| unchanged["project untouched"]
  swap --> emit["publish Arc snapshot + project-changed"]
  unchanged --> error["IpcError to the UI"]
```

Nothing else touches a `Project`: not a job, not the shell, not the UI. A job that wants a model
change (an import finishing, a relink) calls `JobHost::edit`, which runs the same command path under
the same lock and waits while a gesture is open (`jobs::edit_when_idle`).

## 2. `Command`

`crates/app-core/src/command.rs:141`:

```rust
pub trait Command: Send + Sync + Debug {
    fn label(&self) -> HistoryLabel;
    fn apply(&mut self, project: &mut Project) -> Result<(), CommandError>;
    fn revert(&mut self, project: &mut Project);
    fn scope(&self) -> CommandScope { CommandScope::Timeline }
}
```

- `apply` may remember what it removed so `revert` restores the project exactly; `revert` only runs
  after a successful `apply` and cannot fail.
- `label()` is a **stable key** (`HistoryLabel`), never display text; the UI translates it. Variants
  are never renamed or reused (ADR-0003 §5).
- A command fixes the ids it will create in its constructor or first `apply` (via `timeline::IdPool`),
  so redo recreates the same ids that later history entries may reference.
- `Batch` (`command.rs:153`) applies children in order and reverts them in reverse; if a child
  fails, the already-applied children are reverted and the batch returns that error, so a batch is
  atomic.

Most timeline commands work on a clone of the project, swap `project.tracks` in only when the result
validates, and keep the previous tracks for `revert`. That makes every edit transactional without
each one repeating the "apply to a draft" code.

Clones and history entries share the clips an edit does not change ([02 §3](02-domain-model.md)):
copying the tracks costs 16 bytes and a reference count per clip, and an entry owns only the clips
it rewrote. Moving a clip rewrites nothing, so a trim on the magnetic main track, which moves
hundreds of clips, still copies one. The sharing ends at any `&mut` access to a field other than
`start`, so code that walks every clip (`normalize_links`, `normalize_transitions`) checks before it
writes. The test `the_history_shares_the_clips_an_edit_does_not_change` (`document.rs`) and the
memory limit in `crates/app-core/tests/history_memory.rs` catch a helper that does not.

**Open compound** (task 0640, design `compound-group-speed-curves.md` §4.2). `Document` holds the whole
project (`root()`, `root_snapshot()`, `root_committed()`) and an open path: clip ids from the main
timeline to a compound (`open_path`, `set_open_path`). `project()`, `snapshot()` and `committed()` give
the project with the open timeline's tracks; with an empty path they are the root's own `Arc`. While a
path is open, a `CommandScope::Timeline` command is wrapped in `InTimeline`, which swaps the nested
timeline into the project, runs the command unchanged, swaps it back, lets every compound around it
follow the length of its content (`fit_clip`) and validates the root. `CommandScope::Project` commands
(`RemoveMedia`, `RemoveClipsOfMedia`, `RelinkMedia`, and a `Batch` with one of them) run on the root.
Every entry stores its path, and undo, redo and `jump_to` open it (its longest prefix that is left).
The path is session state: no edit, not saved. Jobs edit another timeline with `at_path`.

In the shell the split is by purpose. `AppState::snapshot()` and `committed()` are the open timeline: what
the UI, the preview, playback and every tool keyed by clip ids use. `root_snapshot()`,
`root_at_revision()` and `SaveSnapshot` are the whole project: save, save as, autosave, recovery, cover,
export (also by MCP), loudness and the "used" badge of the media. Never write or export `snapshot()`.
`AppState::open_compound` opens a path, pauses and maps the playhead; undo into another timeline pauses
and clamps it. A replaced project opens on its main timeline (`src-tauri/src/compound_tests.rs`).

**Frame rate that follows the footage** (task 1003, design `project-lifecycle.md` §12). `app-core`'s
`footage_rate.rs` says which common rate a video has, whether it suits the project's (whole multiples, 29.97 as
30) and how much of the timeline has which rate. The three edits that can put the first video on an empty
timeline (`addClips`, `createAutoEdit`, MCP `add_clip`) go through `AppState::edit_adding`. While
`Session.rate_open` is set (a new project whose rate nobody chose), `match_first_footage` runs the edit on a
trial copy and, when the footage does not suit, builds it again on the new frames and records a `Batch` of
`SetProjectSettings` and the edit, with the label of the edit: one undo step. Every other edit passes
`Session::frame_rate_notice`, which raises `frame-rate-notice` once per unsuitable rate (`Session.known_rates`).
Both fields are session state: not saved, and set again for each project.

## 3. Command catalogue

| Command | `HistoryLabel` | What it does | Fails when |
|---|---|---|---|
| `AddTrack` | `addTrack` | inserts an empty track, clamped into its section | — |
| `RemoveTrack` | `removeTrack` | removes a track and its clips; links and groups left with one clip are cleared | main track |
| `RenameTrack` | `renameTrack` | non-empty name | empty name |
| `SetTrackVolume` | `setTrackVolume` | a track's volume `0..=4`; a gesture; works on locked tracks and the main track (F2.81) | unknown track, value not finite or out of range |
| `SetTrackAudio` | `setTrackAudio` | replaces a track's mixer strip (pan, equaliser, compressor, ducking); a gesture; works on locked tracks (task 0730) | unknown track, setting out of range |
| `SetMasterVolume` | `setMasterVolume` | `Project.master_volume` `0..=4`; a gesture (F2.81) | value not finite or out of range |
| `SetMasterLimiter` | `setMasterLimiter` | `Project.master_limiter` on/off (task 0611); no entry when unchanged | never |
| `RenameProject` | `renameProject` | non-empty name | empty name |
| `SetProjectMetadata` | `setProjectMetadata` | some or all of the YouTube title, description, hashtags and chapters, tidied (task 0990, [02](02-domain-model.md) §6.9); one step | a text, hashtag list or chapter list over its limit, a chapter without a title or out of range, two chapters in one second (`InvalidMetadata`) |
| `SetProjectSettings` | `setProjectSettings` | canvas size, frame rate, sample rate | out-of-range settings |
| `AddMedia` | `importMedia` | one import job's assets, in input order | duplicate id, invalid asset |
| `RemoveMedia` | `removeMedia` | removes assets (the UI removes their clips in the same batch) | asset still used by a clip or the background |
| `RelinkMedia` | `relinkMedia` | points assets at another file (one item, or a whole folder's matches) | kind change, invalid asset |
| `AddClips` | `addClips` | media and colour cards by append / insert / drop | unknown media, wrong or locked track, overlap |
| `MoveClips` | `moveClips` | drag or nudge: time + optional track for a whole selection | locked track, kind mismatch, overlap, invalid result |
| `TrimClip` | `trimClip` / `rippleTrimClip` / `setClipDuration` | one clip edge, clamped; with ripple the later clips on its track move with the edge (`setClipDuration` is the inspector's numeric length: the end edge, clamped, no ripple) | locked track, invalid result, overlap while rippling |
| `AddMarker` / `RemoveMarker` / `UpdateMarker` | `addMarker` / `removeMarker` / `updateMarker` | a timeline marker or one clip's marker; lists stay sorted; a clip marker's time is an offset inside the clip | unknown or duplicate marker, time outside the timeline/clip, locked clip track |
| `RenameClip` | `renameClip` | trims and sets the display name | empty name, unknown clip |
| `SetClipColor` | `setClipColor` | sets or clears the clip's colour label | unknown clip |
| `ApplyClipAttributes` | `pasteAttributes` | one target's visual and audio props replaced by a fitted copy of the source's; a paste is one `Batch` | unknown clip, value out of range for the target |
| `SplitClips` | `splitClips` | splits at the playhead (each half ≥ 1 frame) | no clip to split, locked member |
| `DeleteClips` | `deleteClips` / `rippleDeleteClips` / `cutClips` | delete, ripple delete, or the delete half of a cut | nothing selected, overlap while rippling, locked track |
| `GroupClips` / `UngroupClips` | `groupClips` / `ungroupClips` | puts clips (with their linked and grouped companions) into one new group, or dissolves the whole groups of the listed clips (F2.91, task 0640) | fewer than two clips, none grouped, member on a locked track |
| `CombineClips` | `combineClips` | clips with their linked and grouped companions become one compound clip on the main track (if a main clip is among them), the lowest selected video track or a new one; they keep their ids; what sticks out of the main clips ripples (F2.90, task 0640) | no clip that draws or main clips that are not neighbours (`NotCombinable`), blank name, locked member, overlap off the magnetic track |
| `UncombineClip` | `uncombineClip` | the clips of a compound go back to the timeline, trimmed to what it shows; its own properties are dropped | not a compound, speed, reverse or a curve on it (`CompoundRetimed`), locked track, nothing to take its place on the main track |
| `DeleteGap` | `deleteGap` | closes a gap on one track and pulls followers | no gap there, locked track, overlap |
| `TrimToPlayhead` | `trimToPlayhead` | Q / W: cuts the part of clips left or right of the playhead | nothing changed, locked track |
| `SetMagnetic` | `setMagnetic` | turns the magnetic main track on or off (on = repack) | — |
| `PasteClips` | `pasteClips` / `duplicateClips` | paste at the playhead, or duplicate after the selection | empty clipboard, removed media |
| `SetClipProperty` | `setClipProperty` | one inspector property (visual or audio) on every listed clip that has it; whole values (`position`, `crop`, ...) or one field of each clip's own value (`positionX`, `scaleXKeepRatio`, `rotateBy`, `cropLeft`, `flipHorizontal`, ...; for sound also `fadeInCurve`, `fadeOutCurve`, `denoise`, `pitch`, `enhance`, `equalizer`, `compressor`, `voiceEffect`, task 0730; `frameInterpolation`, `motionBlur`, `videoDenoise`, task 0780) so a multi-clip edit keeps each clip's other fields; fades and crop edges clamp per clip; a gesture for sliders. With `at` (the playhead) a keyframed property gets the keyframe at the frame-snapped `at` written or created (field values edit the value evaluated there); static properties ignore `at` | no clip has it, out-of-range value, locked track, `at` outside a clip whose property is keyframed |
| `ReduceNoise` | `reduceNoise` | stores the learned noise profile of each clip and turns noise reduction on where it was off (task 0730, `pro-audio.md` §3.4) | unknown clip, no sound, locked track, value out of range |
| `ScaleClipVolumes` | `normalizeLoudness` | multiplies the volume of each clip, keyframes included, clamped to `0..=4` (task 0730); the timeline's own normalising is a `SetMasterVolume` in a `Batch` with the same label | unknown clip, no sound, locked track, factor not finite or negative |
| `ToggleKeyframe` | `toggleKeyframe` | per `AnimRef` (`{ clip, target: { kind: "clip", property } }`): removes the keyframe at the frame-snapped playhead or adds one with the value evaluated there; removing the last keeps its value | no targets, not animatable (`flip`, `fit`, fades, `preservePitch`) or missing on the clip, `at` outside the clip, locked track |
| `MoveKeyframes` | `moveKeyframes` | gesture: listed keyframes move by an absolute offset from the base, rounded to whole frames, clamped per clip into `0..=duration` | unknown keyframe, collision with a keyframe that stays, locked track |
| `SetVolumeKeyframe` | `moveKeyframes` | gesture (F2.80, the volume line): one volume keyframe moves to an absolute clip-local time, rounded to the nearest frame of the timeline and clamped into the clip, and takes a value `0..=4`; easing kept, list stays sorted | unknown clip or keyframe, clip without sound, value out of range, collision, locked track |
| `SetKeyframeEasing` | `setKeyframeEasing` | easing of listed keyframes (named or `bezier`) | unknown keyframe, Bézier out of range, locked track |
| `RemoveKeyframes` | `removeKeyframes` | deletes listed keyframes; a property left without keyframes keeps the earliest removed value | unknown keyframe, locked track |
| `ClearAnimation` | `clearAnimation` | "Remove animation": drops the targets' keyframes, static value = value at the playhead (clamped into the clip) | not animatable, locked track |
| `SetClipAnimation` | `setClipAnimation` | sets or clears one `in` / `out` / `combo` animation on every listed clip that draws; the duration is snapped to whole frames; a combo replaces in and out (and either of them replaces a combo) in the same undo step | no clip draws, empty or invalid duration/version, locked track |
| `SetClipAnimationDuration` | `setClipAnimationDuration` | changes the length of an already set slot, snapped to whole frames; absolute, so a gesture's updates re-apply it; a gesture for the duration field | no listed clip has the slot, locked track |
| `SetClipSpeed` | `setClipSpeed` | speed of video/audio clips and their links: start and used range stay, duration = range / speed, main track ripples, followers keep their content moment; a gesture for the slider | no video/audio clip, under one frame, overlap off the magnetic track, locked track |
| `SetSpeedCurve` | `setSpeedCurve` | speed curve (preset or 2 to 16 points) of video/audio clips and their links; start and used range stay, the duration is the longest whose curve plays no more than the range (less than 200 flicks stay unused), ripple and followers as `SetClipSpeed`, which removes the curve; a gesture for dragging a point | invalid points, no video/audio clip, under one frame, overlap off the magnetic track, locked track |
| `SetClipReverse` | `setClipReverse` | reverse on/off for video/audio clips and their links; nothing moves | no video/audio clip, locked track |
| `InsertFreezeFrame` | `insertFreezeFrame` | splits a video clip at the playhead frame and inserts a `freeze` still of the shown frame; later clips ripple | no clip there, not a video clip, locked track, overlap |
| `ResetClipProperties` | `resetClipProperties` | listed property keys (or all, incl. `preservePitch`, `pan` and `channels`) back to `VisualProps`/`AudioProps` defaults on every listed clip that has them; keyframes of a reset key are dropped | no clips or empty key list, no clip has a key, locked track |
| `ApplySplitLayout` | `applySplitLayout` | 2-4 visual clips placed into the cells of a `SplitLayout` (side by side, top/bottom, three columns, one+two, 2x2 grid), bottom track first, each cropped to its cell's aspect with fit, position, scale and rotation set and their keyframes dropped (task 0560) | count does not match the layout, duplicate or missing clip, a clip without visual props, locked track |
| `SetCanvasBackground` | `setCanvasBackground` | colour, blur (`amount` 0..=1) or image background; a gesture for the blur slider and colour picker | blur amount out of range, unknown media, media that is not an image |
| `AddCaptions` | `addCaptions` (transcription) / `importSubtitles` (import) | a new caption track at the top of the overlay section, one text clip per caption: times rounded to the frame grid (at least one frame), overlaps repaired by moving a start to the previous end (a line left under a frame is dropped), blank lines dropped, words shifted with the rounding and clamped (an invalid word list is dropped); undo removes the track | no caption left, style or `positionY` out of range, text too long |
| `SplitCaption` | `splitCaption` | splits one caption at a byte of its text: time = start of the first word at or after the byte (no words: by characters), rounded to the frame grid; words partitioned; the right half is a new clip without a link | not a caption-track clip, bad byte, blank half, a half under one frame, locked track |
| `MergeCaptions` | `mergeCaptions` | two or more consecutive captions of one track become the first one, extended to the last end; texts joined with a space; words shifted (clips without words get words spread by characters when another has words) | fewer than two, other tracks, not consecutive, too long, locked track |
| `AddVoiceover` | `recordVoiceover` | one recorded take (F2.78, no IPC yet: the recorder job of task 0610 B4): adds the audio asset, a new audio track at the top of the audio section and one clip from `start` with the given `source_in`; fixed ids, so redo restores them | not an audio asset, bad times, blank track name, duplicate id or content |
| `RemoveTimeRanges` | `removeSilences` / `cutWords` / `removeFillerWords` | cuts spans of time out of whole tracks and closes them up (§8, "Remove time ranges", task 0720) | unknown track or caption word, an empty range, nothing left on the cut tracks, `NothingToEdit`, a cut track or the track of a listed word locked |
| `AddSpeech` | `textToSpeech` | adds synthesised audio assets and one clip per spoken text on new `Speech N` tracks at the top of the audio section, a further track where two lines overlap; existing tracks are never used (task 0720) | no clips, `start < 0`, blank name, media that is not audio, unknown or duplicate media |
| `SetBeatMarkers` | `detectBeats` / `clearBeats` (no beats) | replaces the clip markers in the beat colour, detected and tapped ones; other markers stay (task 0740, design `beats.md`) | unknown clip, `NothingToEdit`, locked track |
| `cut_to_beats` (makes the command) | `cutToBeat` | the main track cut to the beat markers of a track: a `Batch` of `SplitClips`, or `ShortenToBeats` (every clip ends on a beat, the track closes up, others follow, the music's track stays; design `beats.md` §5) | unknown track, bad choice, `NothingToEdit`, *shorten* with music on or linked to the main track, locked track |
| `SyncClips` | `syncByAudio` | moves clips, with those linked to them, to an offset from a clip that stays; cuts what would lie before 0, bumps a clip without room to a free or new track (task 0810, design `audio-sync.md` §4) | unknown clip, `NothingToEdit` (in sync already), a linked clip wholly before 0, locked track |
| `split_at_scene_cuts` (makes the command) | `splitAtSceneCuts` | a `Batch` of `SplitClips` at the first project frame that shows the other side of each cut (speed, curves and reverse counted in; task 0770, design `motion-analysis.md` §3) | unknown clip, not a video media clip, `NothingToEdit`, locked track |
| `StabilizeClip` | `stabilizeClip` | sets level and zoom, and stores a new motion path if it has one (paths of the media inside it go) | unknown clip, no video, a path of other media, `NothingToEdit`, locked track |
| `RemoveStabilization` | `removeStabilization` | turns it off; the path stays | unknown clip, `NothingToEdit`, locked track |
| `SetCutoutSubject` | `setCutout` | what a clip's matte shows, people or a tracked object with brush marks; with an `EffectRef` also adds the background removal effect, first in the stack, if the clip has none (task 0930, design `local-cutout.md` §3) | unknown clip, a clip that does not draw, a region that does not fit the clip, marks out of range, `NothingToEdit`, locked track |
| `AddCutoutMarks` | `cutoutMarks` | one brush stroke: source points at a timeline time, stored in the object's box at the frame on screen | as above; a people subject, a time outside the clip or the tracked span, a point more than a box length away, over 32 marks |
| `ClearCutoutMarks` | `cutoutMarks` | removes every mark | unknown clip, no marks (`NothingToEdit`), locked track |
| `RemoveTrackedRegion` | `removeTrackedObject` | deletes a tracked region; keyframes made from it stay; runs on the whole project, also from inside a compound | unknown region, `RegionInUse` while a clip anywhere cuts it out |
| `AutoReframe` | `autoReframe` | `fit = fill`, one scale and new `position` keys per clip | unknown clip, no picture, `NothingToEdit`, locked track |
| `copy_highlights` (makes the command) | `addHighlights` | a `PasteClips` of parts of one video clip at the end of the main track, each with its part of the linked sound (a new link per part) and of the captions on visible tracks (not linked); the clip itself stays. For 9:16 the shell puts it in a `Batch` with `SetProjectSettings` and `AutoReframe` (task 0970, design `auto-highlights-edit.md` §5) | unknown clip, not a video media clip, no range, one under a frame, outside the clip or over another, main track locked |
| `build_auto_edit` (makes the command) | `autoEdit` | a `PasteClips` of the segments of an `AutoEditPlan` at the end of the main track, with the music, its beat markers and a fade-out on a new audio track (task 0970, §6) | no segments (`NothingToEdit`), unknown media, main track locked |
| `RemoveObject` | `removeObject` | stores an `ObjectRemoval` and its patch media and shows it on the clip, in place of a removal of the same tracked object (task 0940, design `object-removal.md` §5.2) | unknown clip, not a video media clip, a removal of other media or content, more than 4 on the clip or 256 in the project, locked track |
| `ShowObjectRemoval` | `removeObject` / `restoreObject` | shows the clip without the object of a stored removal, or with it again | unknown clip or removal, one of other media, `NothingToEdit`, more than 4, locked track |
| `ApplyUpscale` | `upscale` | stores an `Upscale` and its media and shows it on the clip (task 0980, design `video-upscaling.md` §5.1) | unknown clip, one of other media, not a video, over 64 in the project, locked track |
| `ShowUpscale` | `upscale` / `showOriginal` | shows a stored larger picture on a clip of its video, or the original again | unknown clip or upscale, one of other media, `NothingToEdit`, locked track |
| `RemoveUpscales` | `removeUpscale` | takes every larger picture of a video and its media out of the project; the files stay | `NothingToEdit`, a clip on a locked track shows one |
| `RestoreVersion` | `restoreVersion` | swaps the whole project for a kept version (task 0800, design `versions-archive.md`); media with the same id and content and LUTs with the same id keep their current paths | a version of another project |
| `Batch` | chosen by caller | several edits as one entry (e.g. remove media + its clips) | first failing child |

Selection is **not** in the model: the UI owns it and passes clip ids to every command. The clip
clipboard lives in `AppState` as `ClipboardContent` (deep copies, source track, offset from the
earliest clip, `on_main` flag) and never in the project or in history. The attribute clipboard
(F2.96) sits next to it as `ClipAttributes` (visual and audio props only) and is cleared when the
document is replaced.

## 4. Gestures

A drag or a slider is one history entry but many visual states (ADR-0006 §4). The protocol lives in
`Document` (`crates/app-core/src/document.rs:190`) and the UI drives it through `EditPhase`:

| Phase | `Document` call | Effect |
|---|---|---|
| `Update` | `gesture_update` | applies the command to a clone of the gesture's **base**, replaces the visible project, records nothing; opens the gesture if none is open |
| `Commit` | `gesture_commit` | applies to the base, closes the gesture, records **one** entry; without an open gesture it is a plain `execute` |
| — | `gesture_cancel` | restores the base, records nothing |

Rules that make this safe:

- Every gesture command carries **absolute** values (new start, new edge time), never a delta
  from the previous update, because each update starts again from the base. A delta from the
  base is fine: `setClipProperty` with `rotateBy` adds its degrees to the rotation the clips had
  when the gesture opened, not to the last update.
- Updates and the commit must be the same kind of command (`CommandError::GestureMismatch`); a new
  gesture type cancels the open one first.
- While a gesture is open `Document::execute` fails with `GestureInProgress`, so a keyboard command
  cannot interleave with a drag.
- `undo` and `redo` while a gesture is open just cancel it (ADR-0006 §3).
- `Document::committed()` returns the gesture's base, so save and autosave never write a half-drag.
- A job's edit waits for the gesture to close (`edit_when_idle`, 50 ms retries) instead of landing
  inside it.

The UI side (`ui/src/ipc/gesture.ts`) adds the transport rules: at most one update per animation
frame, coalesced to the latest value, never more than one in flight, all gesture traffic on one
queue so a late update can never arrive after its commit, and `cancelGesture` on Escape, window blur
or lost pointer capture.

## 5. History

`Document` keeps two stacks of `Entry { id, command }`:

- `execute` / a gesture commit clears the redo stack and pushes one entry; at most
  `DEFAULT_HISTORY_LIMIT = 500` entries are kept (a batch and a gesture count as one). The dropped
  entry's id becomes the history floor.
- `HistoryPosition` is the id of the newest applied entry (0 for the initial state, or the floor
  after a drop). Two equal positions of one document mean the same committed state, which is how
  "unsaved changes" is decided without comparing projects: save stores the position; a project is
  dirty when the position differs or a gesture is open.
- `undo_label` / `redo_label` are the keys for menu text ("Undo Trim Clip").
- `history_labels`, `history_cursor` and `history_len` feed the history panel; `jump_to(target)`
  performs any number of undo/redo steps as one call, cancels an open gesture first, and fails with
  `HistoryOutOfRange` without changing anything when the target is past the end.

`Document` is owned by one thread. Readers get `Arc<Project>` snapshots; undo/redo use
`Arc::make_mut`, so they clone (sharing the clips) only while someone else holds a snapshot.

```mermaid
stateDiagram-v2
  [*] --> Clean: new / open / save
  Clean --> Edited: commit (new history id)
  Edited --> Clean: undo back to the saved position
  Edited --> Edited: undo / redo elsewhere
  Clean --> Gesture: pointer down (update)
  Gesture --> Gesture: update (base replaced, nothing recorded)
  Gesture --> Edited: commit (one entry)
  Gesture --> Clean: cancel (base restored)
```

## 6. Magnetic main track and track layout

`project.magnetic` is the "no gaps" switch. While it is on, `timeline::repack_main`
(`crates/app-core/src/timeline.rs:64`) rewrites the main track's starts in list order so its clips are
contiguous from 0. Every command that changes main-track membership, length or order calls it.

Consequences the UI relies on:

- Delete and cut on the magnetic main track close the gap automatically, even without Shift.
- Inserting a clip into the main track uses `nearest_boundary`: the nearest clip start, clip end or
  0, ties to the earlier one (design §4.1). The clip lands at a boundary, never in the middle.
- A start trim on the magnetic main track keeps the clip's start and moves its content instead,
  so later clips ripple.
- With magnetic off, the main track behaves like any other track: gaps stay, and overlaps are
  rejected.

Track sections are described in [02](02-domain-model.md) §2. New tracks are clamped into the
section that fits their kind; a command that empties an overlay or audio track on **commit** removes
it (`remove_emptied_tracks`, F1.28), while a drag keeps the layout stable until the pointer is
released.

## 7. Followers and links

Clips off the main track are attached to it by position, not by a stored relationship. Each one has
an `Anchor` (`timeline.rs:223`) resolved against the main track **before** the edit:

| Anchor | Meaning |
|---|---|
| `Inside { clip, content }` | the time lies in main clip `clip`; `content` is `Clip::content_at` the time (the mapped source time, or the offset for images, freeze, colour and text). An anchor clip whose source did not change keeps the exact offset; otherwise `offset_of_content` finds the moment again (a sped-up clip) |
| `Gap { next }` | the time is in a gap before main clip `next` (only with magnetic off) |
| `AfterEnd` | at or after the end of the main track |

`follow_main(before, after, …)` (`timeline.rs:278`) then moves followers so overlays and audio stay
synchronised with the picture:

- A linked member of a main clip that survives moves by that clip's delta; if it is on a locked
  track the whole edit fails.
- Another link group follows as one unit by the anchor of its earliest member.
- Every other clip follows its own anchor. If the anchor clip was removed it goes to the removal
  point — or is deleted when `delete_inside` is set and it lay entirely inside the removed clip.
- Moved clips are placed per track; a collision bumps the clip to the nearest free track of the same
  kind (overlays search upward first, audio downward first) or to a new track next to its own.

Links are `LinkId` values shared by members (`timeline::expand_links`). A command that removes or
unlinks clips ends with `normalize_links`, which clears a group left with fewer than two members.

Groups (`GroupId`, F2.91, design `compound-group-speed-curves.md` §2) are a hand-editing aid, not an
attachment. Moving, deleting, cutting, copying and duplicating expand the listed clips with
`timeline::expand_selection`: every clip that shares a link **or** a group, to a fixed point. Trim,
split, trim to playhead, speed and following use links only, so each grouped clip off the main track
follows its own moment. `finish_tracks` runs `normalize_groups`; the commands that remove clips
without it (`RemoveTrack`, `RemoveClipsOfMedia`, `MergeCaptions`) call it themselves. A clip made
from a member (detached sound, freeze frame, right half of a split caption) is in no group.

## 8. Clip operations in detail

**Add (`AddClips`).** Sources become clips at start 0: a video takes the media's whole duration, an
image `DEFAULT_IMAGE_DURATION` (5 s today; preferences later), an audio file goes to an audio track,
a colour card `DEFAULT_COLOR_DURATION`. `Placement` decides where:

| Placement | Behaviour |
|---|---|
| `Append` | end of the main track; audio-only media at the end of the first unlocked audio track, or a new one |
| `Insert { at }` | main track at the nearest boundary; later main clips ripple and followers follow |
| `Drop { track, start }` | on a given or new track at `start`; on the magnetic main track it is an insert |

**Move (`MoveClips`).** The anchor clip goes to `start`, every other clip keeps its offset. A
vertical move is allowed only when all clips are on the anchor's track (or linked to one that is), group members that come along included;
otherwise `track` is ignored and only time changes. A clip that would start before 0 or overlap
fails with `Overlap` — except on the magnetic main track, where insertion order decides. There the
companions of the moved main clips shift by the actual change of the main clip they are linked to,
else of the first main clip of their group, and hand that shift on through their own links and
groups (`CompanionShifts`), so overlays and their sounds keep their offset to the block.

**Trim (`TrimClip`).** The edge is **clamped**, never rejected: to the source range (`source_in >=
0`, source end `<= media duration`, with the clip's speed and direction via `Clip::extend_room`), to
at least one project frame, to neighbouring clips (except on
the magnetic main track) and to the same limits of linked members that shared the edge. A start trim
moves `source_in` with the edge so the picture stays put (`Clip::sub_source`, which also moves the window of a speed curve; on a reversed clip the end edge moves
`source_in`); on the magnetic main track the clip keeps
its start and the content shifts instead. Keyframes are retimed (`Animated::window`): where a trim
drops keyframes on a side, a keyframe with the value evaluated at the new edge is inserted first
(the curve of an eased segment is split by de Casteljau subdivision), so the visible animation
inside the clip is unchanged; extending an edge holds the edge value. Fades are shortened.

**Split (`SplitClips`).** A clip splits only when the playhead lies strictly inside with both halves
at least one project frame long. Both halves get the `source_in` of their part (`Clip::sub_source`, video and
audio; images keep 0; speed and reverse are kept), the same props with keyframes windowed to each half (boundary keyframes at the cut on both halves, as for a trim), no fade-in; the left half loses its
fade-out. Right halves of one link group share one new link, those of one group one new group (a lone one
ends ungrouped). Nothing moves, so nothing follows.
A caption with word timings divides its text at the first word that starts at or after the cut
(left: the text before it, trimmed; right: the rest, words shifted in time and bytes); when every
word is on one side both halves keep the text and the other half has no words.

**Keyframes in other edits (task 0520).** A speed change scales keyframe offsets by
`new_duration / old_duration` (rounded to flicks; keyframes that collide keep the first), so they
stay on the same content (`timeline::scale_keyframes`). When the old or the new timing is a speed
curve, keyframes and clip markers go to the moment that shows their old content
(`timeline::remap_keyframes`). A freeze frame holds every animated
property at its value at the freeze point (`Clip::hold_animation`). A pasted attribute set is
windowed to the target's length like a trim. Keyframe times written by commands are the playhead
quantised down to its project frame, minus `clip.start` (`command::keyframe_time`).

**Word timings in other edits.** Trims, ripples and follower shifts (`timeline::retime_keyframes`)
shift words with the content and clamp them into the clip; `SetText` re-times them
(`captions::retime_words`, deterministic per gesture update because updates start from the base);
moves and copies change no clip-local time. A caption cannot move to a text track or back (kinds
differ).

**Delete.** `DeleteClips` removes the selection with its linked and grouped companions. On the magnetic main track
it repacks; with `ripple` on a non-magnetic main track later clips shift left by the removed length
before them. When the main track closes up, followers follow and those entirely inside a removed
main clip are deleted with it. With only other tracks, `ripple` closes gaps per track.

**Gap (`DeleteGap`).** The gap is the free span containing `at`, including the span before the first
clip. Later clips on the track and their linked members move left by its length; main-track changes
make followers follow.

**Remove time ranges (`RemoveTimeRanges`, task 0720, design `speech-tools.md` §3).** Silences, words
and filler words are all lists of time ranges, rounded to the nearest frame.
- *Cut tracks:* the given tracks closed over links (`cut_scope`; caption tracks never count). Every
  range is cut out of all of them and one monotone map of time moves the rest up, so picture and
  sound stay in sync at any speed, also with J/L cuts. The parts come from `split_clip`; the first
  one keeps the clip id, parts of one link group between the same two ranges stay linked, and each
  new cut gets a 5 ms audio fade against clicks. A rest under one frame goes with its range.
- *Captions* move with the same map and are never split; listed words, and words wholly inside a
  requested range, leave the text (`captions::remove_words`).
- *Other clips* follow only when the main track is cut, by the same map instead of `follow_main`:
  deleted inside a range, else moved with their start and trimmed at the next clip. They never change
  track. Locked tracks and project markers stay.

**Trim to playhead (Q / W).** Same clamping, links, ripple and following as `TrimClip`, applied to
every clip the playhead lies strictly inside; with an empty selection the main-track clip under the
playhead is used. Clips on other tracks trim before main-track clips, so they are not moved away
first.

## 9. Validation and errors

Every command that can change the shape of the timeline validates its result before swapping it in
(`next.validate().map_err(CommandError::InvalidResult)`), so a bug can never leave a broken project
on screen. The error surface is `CommandError`; the IPC layer maps it (`ipc/error.rs:82`):

| `CommandError` | `IpcError.kind` |
|---|---|
| `Overlap` | `overlap` |
| `TrackLocked` | `trackLocked` |
| everything else | `invalidEdit` |

`overlap` and `trackLocked` get their own kinds because the UI treats them differently: during a
drag the last valid state stays visible instead of an error banner, and a locked track says which
gesture is impossible.

## Links

- [ADR-0006 — Edit transactions](../adr/0006-edit-transactions.md): gestures, batches, replacement
  from base
- [ADR-0003 — IPC conventions](../adr/0003-ipc-conventions.md): stable keys and `editPhase`
- [timeline-editing design](../design/timeline-editing.md): the full behavioural spec
- [compound-group-speed-curves design](../design/compound-group-speed-curves.md) (task 0640): groups, speed
  curves, compound clips and the open path
- [02 — Domain model](02-domain-model.md), [05 — IPC contract](05-ipc-contract.md)
- [diagrams/030 — Command and gesture](diagrams/030-command-and-gesture.md),
  [diagrams/020 — Timeline model](diagrams/020-timeline-model.md)
