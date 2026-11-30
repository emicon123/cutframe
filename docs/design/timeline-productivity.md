# Design: markers, clip labels, ripple trim and selection tools

- **Status:** Proposed (task 0630).
- **Features:** F2.88, F2.89, F2.92, F2.93, F2.94, F2.96, F2.97, F2.98, F2.99.
- **Decisions:** ADR-0002 (project file), ADR-0003 (IPC), ADR-0006 (edit transactions). No new ADR:
  nothing here changes a `CLAUDE.md` rule.
- **Depends on:** `docs/design/timeline-editing.md` (clip model, commands, snapping, §9 migrations).

## 1. Goal and non-goals

Everyday editing speed-ups: markers on the timeline and on clips, clip names and colour labels,
adjustable track height and thumbnail size, a numeric clip length, copying clip attributes, an
in/out range on the timeline, selecting clips forward or backward from the playhead, and ripple trim
on any track.

**Non-goals** (hobby scope, `CLAUDE.md`):

- Marker categories, marker-driven chapter export, marker import from other NLEs.
- A system clipboard for attributes (they live in the app session, like the clip clipboard).
- Effect stacks and transitions: the model has no effect list yet, so "attributes" means the clip's
  `VisualProps` and `AudioProps` (transform, opacity, crop, flip, fit, volume, fades).
- Roll/slip/slide trims, sync locks and track targeting. Only ripple trim is added.
- Exporting only the in/out range (export arrives in a later stage; the range is UI state now).

## 2. User flow

| Action | Input | Result | History |
|---|---|---|---|
| Add timeline marker | `M`, or the markers panel's add button | a marker at the playhead with the default colour | one entry (`addMarker`) |
| Add clip marker | markers panel, "Add clip marker" for the clip under the playhead | a marker at that offset inside the clip | one entry (`addMarker`) |
| Edit a marker | markers panel: label field, colour swatch | label/colour change | one entry per committed edit (`updateMarker`) |
| Remove a marker | markers panel row | marker disappears | one entry (`removeMarker`) |
| Jump to a marker | click the flag on the ruler, or a row in the markers panel | playhead moves; no edit | — |
| Rename a clip | Inspector's clip section, or the clip context menu | name changes on the clip | one entry (`renameClip`) |
| Clip colour label | Inspector colour palette | the clip is drawn in that colour | one entry (`setClipColor`) |
| Clip length | Inspector duration field | the clip's end is trimmed to start + length, clamped | one entry (`setClipDuration`) |
| Copy attributes | `Ctrl+Alt+C`, context menu | the clip's visual and audio props go to the attribute clipboard | — (no edit) |
| Paste attributes | `Ctrl+Alt+V`, context menu | props replace those of the selected clips, fitted to their lengths | one entry (`pasteAttributes`) |
| Track height / thumbnail size | timeline view menu | UI preference, no model change | — |
| Set in / out | `I` / `O` | range marks at the playhead; `Shift+I`/`Shift+O` clears | — (UI state) |
| Select forward / backward | `Ctrl+Shift+→` / `Ctrl+Shift+←` | clips starting at or after / ending at or before the playhead join the selection | — (UI state) |
| Ripple trim | toolbar toggle, then drag a clip edge | the trimmed clip and every later clip on its track move together | one entry (`rippleTrimClip`) |

## 3. Model (`app-core`)

### 3.1 Markers

```rust
pub struct Marker {
    pub id: MarkerId,
    /// Project markers: timeline time. Clip markers: offset from the clip's start.
    pub time: Time,
    pub label: String,
    pub color: Rgba8,
}
```

- `Project.markers: Vec<Marker>` — sorted by `time`, unique ids, `0..=MAX_IPC_FLICKS`.
- `Clip.markers: Vec<Marker>` — sorted by `time`, unique ids, `0..=clip.duration`. They move with
  the clip and are retimed (clamped into the clip) when it is trimmed or split.
- A marker's `label` may be empty; the UI shows the time when it is. `color` is the flag colour.
- Marker ids are UUID v7, like every other id, and are not in the same uniqueness set as project,
  track and clip ids (a marker id never names another object).

### 3.2 Clip labels

```rust
pub struct Clip {
    // …
    /// UI label colour; `None` draws the track's colour.
    pub color: Option<Rgba8>,
}
```

`Clip.name` already exists (it comes from the media file name) and becomes editable.

### 3.3 Attribute clipboard

`ClipAttributes { visual: Option<VisualProps>, audio: Option<AudioProps> }` is copied from one clip
and applied to others. It lives in the shell session next to the clip clipboard: not in the project,
not in history, cleared when the document is replaced.

Pasting fits the props into the target clip:

- `visual` is copied only onto clips that draw, `audio` only onto clips that make sound;
- keyframes beyond the target's length are dropped, the rest keep their times;
- fades are clamped so `fadeIn + fadeOut <= duration`;
- the result must pass `VisualProps::check` / `AudioProps::check`, otherwise the paste fails and
  changes nothing.

## 4. Commands

| Command | Label | Notes |
|---|---|---|
| `AddMarker { target, marker }` | `addMarker` | `target` is the project or a clip; inserted sorted |
| `RemoveMarker { target, marker }` | `removeMarker` | |
| `UpdateMarker { target, marker, time?, label?, color? }` | `updateMarker` | re-sorts when `time` changes |
| `RenameClip { clip, name }` | `renameClip` | trimmed name must be non-empty |
| `SetClipColor { clip, color }` | `setClipColor` | `None` restores the track colour |
| `SetClipDuration` | `setClipDuration` | implemented as an end-edge `TrimClip` with its own label |
| `TrimClip { …, ripple }` | `trimClip` / `rippleTrimClip` | §5 |
| `ApplyClipAttributes { clip, visual, audio }` | `pasteAttributes` | one per clip in a `Batch` |

`MarkerTarget` is `Project` or `Clip(ClipId)`; every marker command names it, so one implementation
serves both kinds. Locked tracks reject clip-marker edits (`trackLocked`).

`SetClipDuration` and the ripple trim reuse `TrimClip`'s clamping (source range, one frame,
neighbours) so numeric input can never produce an invalid clip.

## 5. Ripple trim

`TrimClip` gains `ripple: bool` (default `false`).

- **End edge:** trim the end to the requested time, then shift every clip on the same track that
  starts at or after the original end by the same delta. Later clips move right when the clip grows
  and left when it shrinks.
- **Start edge:** the start stays, the content shifts (`sourceIn += d`), the end moves by `-d`, and
  the followers shift by `-d`. This is the behaviour the magnetic main track already has.
- Clips linked to a shifted clip shift in time on their own tracks, so link groups stay in sync.
- A shift that would overlap a clip, or move one before 0, fails with `overlap` and changes nothing.
- On the magnetic main track the existing ripple wins: the flag is accepted but changes nothing.
- The magnetic main track and link groups keep their existing rules; ripple trim only adds the
  non-main-track shift.

## 6. UI state (not in the model)

- **Markers panel:** a panel opened from the timeline toolbar. Lists project markers, then the
  selected clip's markers; each row jumps, edits the label, picks a colour or deletes. Adding uses
  the playhead (project) or the playhead's offset inside the clip under it.
- **Range:** `{ in: Time | null, out: Time | null }` in `timelineViewStore`. The timeline shades
  the region outside the range and draws the in/out handles on the ruler. `I`/`O` set them at the
  playhead; `Shift+I`/`Shift+O` clears them.
- **Track height and thumbnail size:** `uiStore`, persisted in `localStorage` like snapping. Track
  height changes lane geometry (`trackTop`, `trackAt`, hit-testing, renderer, headers); thumbnail
  size scales the filmstrip inside a clip.
- **Ripple trim toggle:** `uiStore`, persisted like snapping.
- **Select forward/backward:** selection helpers in `selection.ts`; the result goes through the
  existing `selectionStore`, with linked members included.
- **Marker snapping:** project marker times join `snapTargets`, so moves, trims and media drops
  snap to them (F1.45). Clip markers are not snap targets because their absolute time changes with
  the clip.

## 7. IPC

New commands (thin handlers, all through `state.edit` so each is undoable):

| Command | Arguments | Result |
|---|---|---|
| `addMarker` | `target`, `time`, `label`, `color` | `MarkerId` |
| `removeMarker` | `target`, `marker` | — |
| `updateMarker` | `target`, `marker`, `time?`, `label?`, `color?` | — |
| `renameClip` | `clip`, `name` | — |
| `setClipColor` | `clip`, `color` | — |
| `setClipDuration` | `clip`, `duration` | — |
| `copyClipAttributes` | `clip` | — |
| `pasteClipAttributes` | `clips` | — |

`trimClip` gains `ripple: boolean`. `ProjectView` gains `markers`; `ClipView` gains `color` and
`markers`. `ui/src/bindings.ts` is regenerated.

```mermaid
sequenceDiagram
    participant UI as React timeline
    participant IPC as src-tauri commands
    participant Core as app-core Document
    UI->>IPC: addMarker(target, time, label, color)
    IPC->>Core: AddMarker command (one history entry)
    Core-->>IPC: ok + new revision
    IPC-->>UI: projectChanged (markers included)
    UI->>UI: redraw ruler flags and the markers panel
```

## 8. Project-file migration (schema v6)

v6 adds `project.markers`, `clip.color` and `clip.markers`. All three are optional on read
(`#[serde(default)]`) and omitted when empty when writing, so a v5 file migrates by bumping
`schemaVersion` alone (v5 is the text-style format of `text.md` §7, and v4 the speed/reverse/pitch
format of `clip-speed-audio.md` §7). The v5 fixture stays as the migration input; a new
`project-v6.json` fixture pins the current written form (with a project marker, a clip marker and a
clip colour).

## 9. Test plan

- **`app-core`:** marker add/remove/update ordering, clip-marker bounds after a trim and a split,
  rename/colour round trips, ripple trim on end and start edges (followers and linked members move,
  overlap is rejected), numeric duration clamping, attribute fitting (keyframes dropped, fades
  clamped), validation rejects unsorted/out-of-range markers, v5 → v6 migration and the v6 fixture
  round trip.
- **Vitest:** marker ordering and next/previous lookup, range normalisation and in/out setters,
  select-forward/backward, snap targets including markers, geometry with a non-default track
  height, marker hit-testing.
- **Golden frames:** none. Markers and labels are timeline chrome drawn on the UI canvas, not part
  of the render graph; the preview and export output does not change.
- **Manual:** `pnpm dev` on Windows: add/jump/edit/delete markers, clip markers, rename and colour a
  clip, set its length, copy/paste attributes, set in/out, select forward/backward, ripple-trim a
  clip on an overlay track, change track height and thumbnail size, then save, reopen and check the
  markers survived.
