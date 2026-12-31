# 04 — Persistence and lifecycle

> **Audience:** `backend` and `frontend`. What is written to disk, how it is written safely, which
> files belong to which schema, and the order of the open/save/autosave/recovery/quit lifecycle.

---

## 1. Files at a glance

| File | Folder | Schema | Written by |
|---|---|---|---|
| `<name>.cutframe` | wherever the user saves | project, `schemaVersion` 28 | Save / Save As |
| `<name>.cutframe.v<n>.bak` | next to the project | the untouched older file | first save over a file loaded from version `n` |
| `preferences.json` | app **config** dir (roaming) | preferences, version 6 | Preferences → Save |
| `presets.json` | app **config** dir | user presets, version 1: `adjust` look presets (task 0540) and `textPresets` `{ id, name, style }` (task 0590, at most 200; an invalid style is dropped with a warning on read) | `savePreset` / `deletePreset`, `saveTextPreset` / `deleteTextPreset` |
| `mcp.json` | app **config** dir (roaming) | the MCP connector switch, `{ "enabled": bool }`; missing = off | Preferences → AI connector |
| `mcp-session.json` | app **data** dir (roaming) | the live bridge: `{ endpoint, token, pid }`, owner-only; deleted on stop/quit | MCP bridge start/stop |
| `recent.json` | app **data** dir (roaming) | recent list, version 1 | open, save, duplicate, rename, remove |
| `covers/<hash>.jpg` | app data dir | a JPEG copy of a project's first poster | home screen, on demand |
| `covers/<id>.jpg` | app data dir | the home-size cover of a project's last export with a cover | export job, on `done` |
| `recovery/<session>.json` + `.lock` | app data dir | one autosave envelope + the live lock | autosave thread |
| `versions/<project id>/<version id>.json` | app data dir | one kept version, envelope version 1, see §10a | Project versions dialog, a save (at most every 10 min), a restore |
| `fonts/<file>.ttf/.otf/.ttc` | app data dir | imported fonts, deduplicated by content hash (ADR-0009 §6) | `import_fonts` |
| `models/whisper/<file>` (+ `<file>.part`) | app data dir | speech models (ADR-0011 §3-4): downloaded on consent, verified by size and SHA-256, then renamed from the part file | transcription job; `delete_speech_model` |
| `<cache root>/media/v1/…` | `<cacheDir or app_cache_dir>/cutframe-cache` | media cache, layout `v1` | preview generation |
| `<cache root>/video/v1/…` | same | proxies ([06](06-media-pipeline.md) §6.1) and render-cache segments ([07](07-preview-and-render.md) §4.4), layout `v1` | proxy and render-cache jobs |

Two rules hold for all of them:

- **Writes are atomic.** `project_file::write_project_file` writes `<name>.tmp`, calls `sync_all`,
  then renames over the target (retrying a `PermissionDenied` rename three times, 100 ms apart,
  because antivirus and sync clients briefly hold new files open). A crash or a full disk leaves the
  old file or the new one, never a mix; a failed write removes the temporary file.
- **Nothing is repaired silently.** A project that breaks an invariant is refused with
  `invalidProject`; a file from a newer app is refused with `projectTooNew`. The only "repair" is
  migration from a version this build understands.

## 2. Project file format

The project is pretty-printed JSON of the model in camelCase, tagged unions for enum payloads:

```jsonc
{
  "schemaVersion": 28,
  "id": "0193…",                     // UUID v7
  "name": "Trip 2026",
  "settings": { "width": 1920, "height": 1080,
                "frameRate": { "num": 30000, "den": 1001 }, "sampleRate": 48000 },
  "background": { "kind": "color", "color": "#000000ff" },
  "mainTrack": "0193…",
  "magnetic": true,
  "markers": [
    { "id": "0193…", "time": 1058400000, "label": "Hook", "color": "#ff5c5cff" }
  ],
  "tracks": [
    { "id": "0193…", "kind": "video", "name": "Video 1", "muted": false,
      "hidden": false, "locked": false, "volume": 1.0,
      "clips": [
        { "id": "0193…", "name": "clip", "start": 0, "duration": 352800000,
          "color": "#4f8cffff",
          "markers": [
            { "id": "0193…", "time": 705600000, "label": "cut", "color": "#ffd166ff" }
          ],
          "source": { "kind": "media", "media": "0193…", "sourceIn": 0 },
          "link": null,
          "visual": { "position": { "value": { "x": 0, "y": 0 } },
                      "scale": { "value": { "x": 1, "y": 1 } },
                      "rotation": { "value": 0 }, "opacity": { "value": 1 },
                      "crop": { "value": { "left": 0, "top": 0, "right": 0, "bottom": 0 } },
                      "flip": { "horizontal": false, "vertical": false }, "fit": "fit" },
          "audio": { "volume": { "value": 1 }, "fadeIn": 0, "fadeOut": 0,
                     "preservePitch": true, "pan": 0.0,
                     "channels": "stereo" } }
      ] }
  ],
  "media": [
    { "id": "0193…", "kind": "video",
      "path": { "absolute": "C:\\media\\a.mp4", "relative": "media/a.mp4" },
      "fingerprint": { "size": 123456, "modified": 1760000000000, "hash": "…" },
      "info": { "container": "mov", "origin": 0, "duration": 352800000,
                "video": { "…": "…" }, "audio": [] } }
  ],
  "metadata": { "title": "Trip", "description": "Two days.", "hashtags": ["travel"],
                "chapters": [{ "start": 0, "title": "Intro" }] },
  "masterVolume": 1.0,
  "masterLimiter": true
}
```

Key rules:

- Times are `i64` flicks ([02](02-domain-model.md) §4). `Time` is `#[serde(transparent)]`, so it is a
  bare number.
- `schemaVersion` is the **first** thing the loader reads; a file without one is malformed, not v1.
- Keyframe lists are omitted when empty, so a file without animation stays readable. Keyframe
  `easing` is a string for the named curves and `{ "bezier": { .. } }` for a custom curve (v8).
- `markers` (project and clip) and a clip's `color` are omitted when empty/`None`, so older-looking
  projects stay small ([02](02-domain-model.md) §3).
- A clip's `animations` is omitted when no slot is set (v9), like the keyframe lists.
- Fingerprints are stored: they key the media cache and decide whether a file changed since import
  ([06](06-media-pipeline.md) §6).

## 3. Load: parse → migrate → validate

`serialization::load` (`crates/app-core/src/serialization.rs:52`):

```mermaid
flowchart LR
  read["read UTF-8 text"] --> json["parse JSON"]
  json --> version{"schemaVersion present and 1..=28?"}
  version -- "no" --> malformed["malformedProject"]
  version -- "> 20" --> newer["projectTooNew"]
  version -- "yes" --> migrate["migrate step by step"]
  migrate --> deser["deserialize into Project"]
  deser --> validate{"Project::validate"}
  validate -- "ok" --> loaded["Loaded { project, source_version }"]
  validate -- "err" --> invalid["invalidProject"]
```

`Loaded.source_version` is what the file *was*; the first save over it makes the backup
([04 §5](#5-save-flow)). `open_project` then resolves relative media paths, replaces the open
project, records the recent entry and starts the background media check and preview prefetch.

## 4. Schema history

`CURRENT_SCHEMA_VERSION = 23`. Each step is a function on `serde_json::Value` with a fixture test that
loads a file written by the previous version (`crates/app-core/tests/fixtures/project-vN.json`).

| Step | Adds | Notes |
|---|---|---|
| v1 → v2 | `media: []` | v1 projects have no media list (design `media-import.md` §8) |
| v2 → v3 | the timeline model of design `timeline-editing.md` §3 | track `locked`; `mainTrack`; track sections; clip `source`, `link`, `visual`, `audio`; `background`; `magnetic` |
| v3 → v4 | speed, reverse, pitch (design `clip-speed-audio.md` §7) | media sources gain `speed: 100`, `reverse: false`; audio props `preservePitch: true` |
| v4 → v5 | text styles (design `text.md` §7) | every text source without `style` gets `V5_DEFAULT_TEXT_STYLE`, a frozen JSON literal of the v5 defaults (`text_style_step`); nothing else changes |
| v5 → v6 | timeline markers, clip markers and the clip colour label (design `timeline-productivity.md` §8) | only the version is bumped: the new fields are optional on read, so an older file loads with no markers and no colour (`crates/app-core/tests/fixtures/project-v6.json`) |
| v6 → v7 | captions (design `captions.md` §7) | every text source gets `words: []` and, in its `style`, the frozen `V7_DEFAULT_HIGHLIGHT` when missing (`caption_step`, self-contained); `TrackKind::Caption` needs no migration |
| v7 → v8 | keyframes (design `effects.md` §8, task 0520) | only the version is bumped (`keyframe_step`, self-contained): `Easing` gains `{ "bezier": { x1, y1, x2, y2 } }`, which no older file uses; fixture `project-v8.json` has keyframed position, opacity, scale, rotation and volume |
| v8 → v9 | clip animations (design `effects.md` §4.6, §8, task 0580) | only the version is bumped (`animations_step`): a clip's `animations` (`in`/`out`/`combo`, each an effect ref and a duration) is optional and omitted when empty, so an older file loads with no animations; fixture `project-v9.json` has all three slots |
| v9 → v10 | filters, adjustments and LUTs (design `effects.md`, task 0540) | `Clip.effects`, `Project.luts` and the `adjust` instance are optional on read, so only the version is bumped (`effects_step`); fixture `project-v10.json` |
| v10 → v11 | transitions (design `effects.md` §8, task 0550) | `Clip.transition` is optional and omitted when absent, so only the version is bumped (`transitions_step`); fixture `project-v11.json` |
| v11 → v12 | blend modes (design `compositing.md` §1, task 0560) | `VisualProps.blend` is optional on read (absent = normal), so only the version is bumped (`blend_step`); fixture `project-v12.json` |
| v12 → v13 | own stickers and shapes (design `stickers-shapes.md` §7, task 0600) | animated GIF/APNG assets gain `info.animated` and their clips `source.loopLen` (one loop of the source), so older stickers start looping (`stickers_shapes_step`); `ClipSource::Shape` needs no migration; fixtures `project-v13.json` and `project-v10-gif.json` |
| v13 → v14 | rich text, curved text (design `text-advanced.md` §7, task 0590) | every text style without `curve` gets `"curve": 0.0` (`text_advanced_step`, so older files round-trip unchanged); text sources may carry `spans` (omitted when empty, validated on load); fixture `project-v14.json` |
| v14 → v15 | stored tracked regions (design `region-tracking.md` §8, task 0766) | `Project.trackedRegions` is optional on read and omitted when empty, so only the version is bumped (`tracked_regions_step`); fixture `project-v15.json` has a region and a title with follow keys |
| v15 → v16 | track and master volume, clip pan (design `audio-basics.md` §7, task 0610) | every track without `volume` gets `1.0`, the project `masterVolume: 1.0`, every clip `audio` object without `pan` gets `0.0` (`audio_basics_step`, so older files round-trip unchanged); the fields are also `serde(default)` on read; fixture `project-v16.json` has a track at 50 %, the master at 80 %, a panned clip and keyframed volume |
| v16 → v17 | clip channel mode, master limiter (design `audio-polish.md` §7, task 0611) | every clip `audio` object without `channels` gets `"stereo"`, the project `masterLimiter: true` (the limiter is on for migrated projects too; `audio_polish_step`); both are also `serde(default)` on read; fixture `project-v17.json` has a left-only clip, a swapped clip and the limiter off |
| v17 → v18 | clip groups (design `compound-group-speed-curves.md` §6, task 0640) | `Clip.group` is optional on read and omitted when absent, so only the version is bumped (`groups_step`); fixture `project-v18.json` has a group over two tracks with one member linked to its sound |
| v18 → v19 | speed curves (design `compound-group-speed-curves.md` §6, task 0640) | the `curve` of a media source is optional on read and omitted when absent, so only the version is bumped (`speed_curves_step`); fixture `project-v19.json` has a curved clip and a split, reversed curved clip, both with linked sound |
| v19 → v20 | compound clips (design `compound-group-speed-curves.md` §6, task 0640) | no older file has a `compound` source, so only the version is bumped (`compounds_step`); fixture `project-v20.json` has a compound with a speed curve that holds a titled group, linked sound and another compound |
| v20 → v21 | pro audio (design `pro-audio.md` §3.5, task 0730) | effects, fade shapes and mixer strips are optional on read and omitted when neutral, so only the version is bumped (`pro_audio_step`); fixture `project-v21.json` has a clip with every effect, shaped fades and a ducked track |
| v21 → v22 | curves and HSL (design `curves-hsl.md` §4, task 0760) | new `adjust` parameters, stored only when set, so only the version is bumped (`grading_step`): an older app cannot read a curve value; fixture `project-v22.json` has two curves and a keyframed HSL slider |
| v22 → v23 | camera motion and stabilisation (design `motion-analysis.md` §4, task 0770) | `Project.motionPaths` and `VisualProps.stabilize` are optional on read and omitted when absent, so only the version is bumped (`motion_step`); fixture `project-v23.json` has a motion path and a stabilised clip |
| v23 → v24 | frame effects (design `retime-image-processing.md` §3, task 0780) | `VisualProps.frameFx` is optional on read and omitted when nothing is set, so only the version is bumped (`frame_fx_step`); fixture `project-v24.json` has a slowed clip with all three |
| v24 → v25 | removed objects (design `object-removal.md` §5, task 0940) | `Project.objectRemovals` and `VisualProps.removals` are optional on read and omitted when empty, so only the version is bumped (`object_removal_step`); fixture `project-v25.json` has a removal, its patch and a clip that shows it |
| v25 → v26 | cutout subjects (design `local-cutout.md` §3, task 0930) | `VisualProps.cutout` is optional on read and omitted for people, so only the version is bumped (`cutout_step`); fixture `project-v26.json` has a clip that cuts out a tracked object with two marks, and a `cutout` effect |
| v26 → v27 | YouTube texts (design `mcp-server.md` §6.3, task 0990) | `Project.metadata` is optional on read and omitted when empty, so only the version is bumped (`metadata_step`); fixture `project-v27.json` has all four texts |
| v27 → v28 | larger pictures (design `video-upscaling.md` §5, task 0980) | `Project.upscales` and `VisualProps.upscale` are optional on read and omitted when empty, so only the version is bumped (`upscale_step`); fixture `project-v28.json` has a clip that shows one |

Steps that write a source shape write it as a **literal** of their own version (v2 → v3 writes
`{ "kind": "text", "content" }`), never by serializing today's model types, so later model changes
cannot change what an old step produces.

The v2 → v3 migration encodes decisions worth knowing:

- The main track is the **last** video track, or a new empty one if the file has none.
- Overlay tracks (video and text) keep their relative order above the main track, audio tracks move
  below it.
- Hand-written v1/v2 clips become grey colour cards on video tracks and titles on text tracks; a clip
  on an audio track fails the migration (`LoadError::Migration`) because it has no media to play.
- `magnetic` becomes `true` only when the main track was already contiguous from 0.
- The background becomes opaque black.

Other files have their own independent versions: preferences 6, recent list 1, recovery envelope 1.
A newer **recent list** is not an error: the app starts with an empty list and backs the file up on
the next write.

## 5. Save flow

`SaveSnapshot.project` is always the whole project (`Document::root_committed`), also while a compound
clip is open; autosave and the cover use the same snapshot. Opening, creating or restoring a project
starts on its main timeline.

```mermaid
sequenceDiagram
  participant UI
  participant Cmd as save_project / save_project_as
  participant State as AppState
  participant Disk
  UI->>Cmd: invoke (Ctrl+S / Ctrl+Shift+S)
  Cmd->>State: save_lock().lock()
  Cmd->>State: save_snapshot()
  State-->>Cmd: SaveSnapshot { committed project, position, generation, file, source_version, dirty }
  alt no file yet
    Cmd-->>UI: false → UI runs Save As
  else has a file
    Cmd->>Disk: spawn_blocking: to_json(with_relative_paths) + atomic write
    Disk-->>Cmd: ok
    Cmd->>State: mark_saved(snapshot, path)
    Cmd->>State: record_recent(entry)
    Cmd-->>UI: true
  end
```

- `save_lock` serialises saves, so two saves never write one file at once or mark clean out of order.
- A save is **not** an undo step and does not change the project.
- `SaveSnapshot.project` is `Document::committed()`: an open gesture's base, never the live drag.
- `mark_saved` records `(generation, history position)`. Edits made while the write ran leave the
  project dirty; a save that finishes after New/Open belongs to another generation and marks
  nothing.
- Media paths are written in their `relative` form when the file is on the project's drive, but the
  open document keeps the absolute path ([§6](#6-media-paths)).
- `save_project` returns `false` when the project was never saved; the UI then runs Save As with a
  proposed name (`defaultFileName`: invalid Windows characters replaced, trailing dots and spaces
  dropped, `.cutframe` appended).

## 6. Media paths

`src-tauri/src/media_paths.rs`, per ADR-0002 §7:

- On save, each asset's `relative` path is computed from the project file's folder (`relative_to`);
  it is `None` when the media is on another drive or above a path the function cannot express.
- On open, a **relative** path that names an existing file next to the project wins over the stored
  absolute path; otherwise the absolute path stays. Moving a project folder with its media therefore
  just works, and a project opened on another machine relinks by proximity instead of by drive
  letter.
- Path comparison is case-insensitive and separator-insensitive (`path_key`), because Windows is.

## 7. Recent projects and covers

`src-tauri/src/recent.rs`:

- `recent.json` = `{ schemaVersion, entries }`, newest first, at most `RECENT_CAP = 30`.
- `RecentEntry`: absolute path (the key), project name, duration at the last open/save, Unix ms of
  the last open/save/duplicate, an optional cover hash, and an optional `customCover` (task 0650;
  omitted when unset, so the file stays version 1 and an older app ignores it).
- Every read-modify-write goes through `AppState.recent_lock`, and a broken or newer file starts as
  an empty list (logged); the next write backs the old one up.
- `list()` reports each file's current mtime; a missing file is shown as missing but never removed
  automatically. Only entries the app recorded can be renamed, duplicated, trashed or revealed
  (`guarded`), so the webview cannot point those commands at arbitrary paths.
- The **cover** is the fingerprint hash of the first media asset, in import order, that has a poster
  (`app_core::cover_hash`). `media://cover/<hash>` reads `covers/<hash>.jpg`, copies it from the
  media cache's poster on first use, and writes it atomically. It lives outside the cache so
  Preferences → Clear cache never blanks the home screen. Unreferenced covers are pruned when the
  list is read (both `cover` and `customCover` count as used).
- A **custom cover** (task 0650): a finished video export with a cover writes its home-size JPEG as
  `covers/<id>.jpg` (`id` = UUID v7 simple form, 32 hex characters, so `media://cover/<id>` serves
  it unchanged) and sets `customCover` on the entry of the project's file
  (`AppState::record_export_cover`, from the export thread under the recent lock). For a project
  without a file the id waits on the session (`Session::cover_override`, dropped when the document
  is replaced) and the first save writes it into the entry. `upsert` keeps a stored `customCover`
  when the new entry has none (opens and saves), rename keeps it, duplicate starts without one, and
  `RecentProject.cover` is `customCover` else `cover`.
- File actions on a recent project keep the list in sync: rename/duplicate move or copy the file and
  update the entry; trash moves the file to the Recycle Bin.

## 8. Preferences

`src-tauri/src/preferences.rs`, `preferences.json` in the app **config** directory:

| Field | Type | Range / default |
|---|---|---|
| `schemaVersion` | `u32` | must equal 6 when sent or written; v1 → v2 turns `language: "en"` into `"system"`, v2 → v3 adds `favoriteEffects`, v3 → v4 adds the `recording*` fields (defaults only), v4 → v5 writes `recordingPlayTimeline: true`, v5 → v6 adds the proxy and render-cache fields (defaults only) |
| `autosaveInterval` | `Time` or `null` | whole seconds in 15..=3600; default 60 s; `null` = off |
| `defaultImageDuration` | `Time` | 0.1 s..=600 s; default 5 s |
| `defaultTransitionDuration` | `Time` | 0.1 s..=10 s; default 0.5 s |
| `language` | `UiLanguage` | `system` (Windows display language), `en` or `pl`; default `system` |
| `cacheDir` | absolute path or `null` | `null` = the app's cache directory |
| `favoriteEffects` | `string[]` | unique kebab-case effect package ids, in the order starred; default `[]`; an id whose package is not installed is kept (reinstalling restores the star) |
| `recordingInput` | `string` or `null` | voiceover input (`AudioInput.id`); `null` = the system default; a device that is gone is not an error (the panel falls back to the default) |
| `recordingChannel` | `InputChannel` | `mix` (inputs 1+2 averaged), `first`, `second`; default `mix` |
| `recordingCountdown` | `bool` | 3 s countdown before a take; default `true` |
| `recordingTimelineSound` | `bool` | the timeline plays aloud during a take; default `true` |
| `recordingLatency` | `Time` | -0.2 s..=0.5 s; default 0; positive moves takes earlier |
| `recordingPlayTimeline` | `bool` | a take plays the timeline from the playhead; `false`: the transport stays paused and the take goes at the playhead; default `true` (v5, task 0611) |
| `useProxies` | `bool` | the preview shows a ready proxy instead of the original (export never does); default `true` (v6, task 0700) |
| `autoProxies` | `bool` | make proxies for heavy media without being asked; default `true` (v6) |
| `autoRenderCache` | `bool` | render heavy parts of the timeline while the app is idle; default `true` (v6) |
| `videoCacheLimitGb` | `u32` | limit for proxies and rendered previews together, in GiB, 5..=500; default 20 (v6) |

- `validate()` rejects out-of-range values with a message naming the camelCase field;
  `sanitize()` is used when reading a file, so a hand-edited value falls back to the default instead
  of blocking start-up. An invalid or repeated `favoriteEffects` id is dropped instead of the list
  being reset.
- A file from another schema version is kept as a backup on the next write, like a project.
- `cache_root()` = `<cacheDir or app_cache_dir>/cutframe-cache`. `CacheInfo` reports the path, size
  as a decimal string (64-bit values do not survive a JS number) and file count; Clear cache only
  ever deletes inside that folder. `cacheDir` must be absolute — a relative one is rejected.
- Preferences are read once on the main thread at start-up; `set_preferences` validates, writes
  atomically and then applies the new interval, cache root and proxy settings to the running app.

## 9. Autosave

`src-tauri/src/autosave.rs`. A dedicated thread wakes on the configured interval (default 60 s) or
on a control message:

| Message | Effect |
|---|---|
| `SetInterval(Some(d))` | next tick after `d` |
| `SetInterval(None)` / `Discard` | disables autosave and deletes this session's envelope |
| `Adopt { old }` | writes the restored project under this session, then deletes the old entry |
| `Shutdown { ack }` | deletes this session's envelope and lock, acknowledges, exits |

Each tick takes a `SaveSnapshot` under a **short** document lock and writes outside it. The decision
is `Autosaver::tick`:

- project not dirty → delete this session's envelope if one was written, record nothing;
- key `(generation, history position)` equal to the last write → do nothing (during a gesture the
  key is the base's, so the base is written once, not per update);
- otherwise write `recovery/<session>.json` (project snapshot + metadata, temporary file then
  rename) and remember the key.

A failed write records nothing, so the next tick retries. The thread is joined with a **2 s**
budget at shutdown (`SHUTDOWN_TIMEOUT`); a stuck disk can delay exit by at most that.

## 10. Recovery

`src-tauri/src/recovery.rs`. The folder is `app_data_dir/recovery`; each session owns
`<session>.json` and holds `<session>.lock` open for the process lifetime.

- An entry is an **orphan** when its lock file can be opened (the previous session is gone) and its
  envelope parses. A file from a newer app is kept, not discarded; a corrupt one is removed.
- `should_offer` decides whether the UI shows it: always when the project was never saved or its
  file is missing; otherwise only when the autosave is newer than the project file's mtime.
- `restore_recovery` loads the project, replaces the open one and tells the autosave thread to
  `Adopt` the old entry: the content is first written under the new session, and only then is the
  orphan deleted.
- `discard_recovery` deletes one orphan.
- On a clean exit the autosave thread deletes this session's envelope and closes the lock. A crash
  skips that, which is exactly what makes the prompt appear on the next start.

The UI offers recovery after the launch path is opened, and only over the view it ends up in (the
editor, or the home screen when nothing was opened).

## 10a. Versions and the archive

Design: `versions-archive.md` (task 0800).

- **Versions** (`src-tauri/src/versions.rs`): the folder is `app_data_dir/versions/<project id>`. The
  envelope holds the project exactly as a save writes it, and `load` runs the normal parse → migrate →
  validate pipeline. Named versions stay until deleted; of the automatic ones (after a save, before a
  restore) the newest 20 stay. A failed automatic version after a save is only logged. A restore is the
  undoable `RestoreVersion` command, not a second open.
- **Archive** (`src-tauri/src/archive.rs`): a background job copies the media, the LUTs and the
  imported fonts of the titles into a new `<project name>/` folder and writes the project file last;
  cancel or failure deletes that folder. `open_project` imports from a `fonts/` folder beside the project
  the families that its titles use and the library lacks.

## 11. Lifecycle

```mermaid
sequenceDiagram
  participant OS
  participant Rust
  participant UI
  OS->>Rust: launch (args, or on macOS RunEvent::Opened, may hold a .cutframe path)
  Rust->>Rust: setup: recovery lock, preferences, recent, jobs, cache, autosave
  Rust-->>UI: webview loads, AppState managed
  UI->>Rust: takeLaunchPath()
  alt path present
    Rust-->>UI: path → open it (no unsaved prompt: nothing is open)
  else no path
    UI->>UI: show home screen
  end
  UI->>Rust: listRecovery() → prompt if any
  Note over UI,Rust: File → New / Open: unsaved prompt first
  UI->>Rust: close the window
  Rust->>Rust: CloseRequested: clean and no export? close : emit quit-requested { unsaved, exporting } and cancel
  UI->>UI: Save / Don't save / Cancel; a running export: cancel it and quit?
  UI->>Rust: cancelJob(export), wait for its job-finished (at most 2 s)
  UI->>Rust: confirmClose() only for Save / Don't save (it also cancels a running export)
  Rust->>Rust: window destroyed → autosave Shutdown (≤ 2 s)
```

Details that are easy to break:

- **Unsaved changes** are decided by `HistoryPosition` + `has_gesture()`, not by comparing projects
  ([03](03-edit-model.md) §5). Saving stores the position; undoing back to it makes the project clean
  again.
- **New / Open / Home** all run behind the same prompt (`fileActions.replaceGuarded`), and a second
  file action while one is running is ignored.
- **A double-clicked project while the app runs** arrives as `open-file-requested`; it is handled
  like File → Open, after the prompt.
- **Quit** only needs the UI for a dirty project or a running export. A clean project without an
  export closes even if the webview is unresponsive.
- **The home screen holds a real, empty untitled project.** The model always has one document; Home
  is a view, not the absence of a project.
- **The window title** is `*<name> - Cutframe` while dirty, `<name> - Cutframe` otherwise.

## Links

- [ADR-0002 — Project file format](../adr/0002-project-file-format.md) and its amendments
- [project-lifecycle design](../design/project-lifecycle.md), [autosave-recovery design](../design/autosave-recovery.md),
  [preferences design](../design/preferences.md), [home-screen design](../design/home-screen.md)
- [02 — Domain model](02-domain-model.md), [05 — IPC contract](05-ipc-contract.md)
- [diagrams/040 — Project lifecycle](diagrams/040-project-lifecycle.md)
