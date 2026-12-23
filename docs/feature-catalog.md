# Feature catalog

The full list of features a modern consumer desktop video editor (the product category Cutframe
targets) is expected to have, ordered from the most fundamental to the most optional. We use it to
audit what already exists and to pick the next work items.

## How to use this list

- Work top to bottom. A tier should be essentially complete before the next one gets serious
  attention; within a tier, rows are ordered roughly by dependency and importance.
- Every row has a stable ID (`F<tier>.<nn>`). Reference it in task files, design docs and commit
  messages (`feat(timeline): ripple delete (F1.43)`). Do not renumber; add new rows at the end of a
  section with the next free number in that tier, or with a suffix (`F1.43a`).
- Update the **Status** column during audits:

| Status | Meaning |
|---|---|
| `?` | not checked yet |
| `done` | implemented, tested, usable end-to-end in the app |
| `partial` | some of it exists (say what is missing in Notes) |
| `missing` | checked, nothing there |
| `n/a` | deliberately out of scope (say why in Notes) |

- **Notes** flag architecture or licence constraints. The most common ones:
  - *LGPL:* FFmpeg is LGPL-only (`CLAUDE.md`). GPL encoders such as `libx264`/`libx265` are not
    allowed; H.264/HEVC encoding must use hardware or OS encoders (NVENC, Quick Sync, AMF, Media
    Foundation) or a permissively licensed software encoder. The bundled OpenH264 (BSD-2, linked
    into the pinned LGPL FFmpeg build) is not covered by Cisco's patent licence, which covers
    only Cisco's own binaries, so since 2026-11-29 the app never uses it on its own: it is
    opt-in through `CUTFRAME_ENCODERS` for tests, CI and debugging (`docs/design/export.md`
    Decisions, F28). Selection lives in
    `engine::export::encoders` (candidate order, session probe, GPL/nonfree guard test).
  - *Model:* needs an ML model; licence, model size, CPU/GPU cost and offline use need an ADR.
  - *Content:* needs a library of licensed assets (music, stickers, stock footage, templates); that is
    a product/legal decision, not just code.
  - *ADR:* cross-cutting; starts with the `architect` agent.

## Work plan

Every feature of tiers 0–3 that is not `done` or `n/a` belongs to exactly one task file in `.claude/tasks/`:
`01xx` tier 0, `02xx`–`04xx` tier 1, `05xx`–`06xx` tier 2, `07xx`–`08xx` tier 3. Design tasks for the
`architect` come before the feature tasks they unblock. Numbers step by 10, so new tasks can be
inserted between existing ones.

## Audit log

| Date | Commit | Scope | Result |
|---|---|---|---|
| 2026-11-21 | `2c0c2f7` | Tiers 0–1 | Tier 0: 6 done, 10 partial, 19 missing. Tier 1: 4 done, 9 partial, 86 missing (no media, clip editing, playback or export yet). |
| 2026-11-22 | `f37e796` | F0.28, F0.29 | Done by task 0006 (edit transactions). Tier 0 now: 8 done, 10 partial, 17 missing. |
| 2026-11-22 | `3841d6f` | F3.31, F3.45 | User decision on the media design: basic HDR→SDR tone mapping and hardware decode move to Tier 1 (Preview section, IDs kept; tasks 0310/0320/0330). Task 0700 and 0750 trimmed. |
| 2026-11-22 | `8174ada` | Tiers 2–3 | Private hobby use (`CLAUDE.md` "Purpose"): 35 rows set to `n/a`; tasks 0620, 0790, 0820 and 0830 removed, others trimmed. |
| 2026-11-30 | `114931d` | macOS port | ADR-0010 (task 0410): new section "Platform: macOS" with F2.106–F2.112 (tasks 0420–0480), all `missing`. |

## Tiers

| Tier | Name | Meaning |
|---|---|---|
| 0 | Foundation | App shell, projects, undo/redo, settings. Nothing else works without it. |
| 1 | Core editing (MVP) | Import → arrange/cut on a timeline → preview → export. The smallest useful editor. |
| 2 | Essential creative tools | Text, transitions, filters, effects, keyframes, masks, audio basics. What users expect on day one. |
| 3 | Advanced / pro | Captions, pro audio and colour, tracking, stabilisation, performance features, interchange. |
| 4 | Smart / AI features | Features that need ML models (segmentation, generation, enhancement). |
| 5 | Ecosystem and online | Cloud, accounts, asset stores, templates marketplace, publishing. Mostly needs product decisions. |

---

## Tier 0 — Foundation

### App shell

| ID | Feature | Notes | Status |
|---|---|---|---|
| F0.01 | App starts into a main editor window with the standard layout: media/library panel, preview, inspector (properties), timeline | `EditorLayout.tsx`: top bar, media bin, preview, inspector, timeline, status bar | done |
| F0.02 | Resizable, collapsible panels; layout persisted between sessions | Media bin, inspector and timeline collapse past their minimum size; View → Media bin / Inspector toggles; sizes and collapsed state in `localStorage` via `useDefaultLayout` (`layout.editor.v1.*`) behind an exception-safe wrapper; Reset panel layout (View menu, Preferences → General). Vitest: `features/editor/layout.test.ts`, `actions.test.ts`. Manual check on Windows pending | done |
| F0.03 | Window size/position/maximised state persisted | `tauri-plugin-window-state` (size, position, maximised), Rust side only; no UI code. Manual check on Windows pending (restart, disconnected second monitor) | done |
| F0.04 | Dark theme (default), consistent design system | `index.html` `class="dark"`, Tailwind tokens + shadcn/ui | done |
| F0.05 | Main menu / command bar (File, Edit, View, Help) with shortcuts shown | `MainMenu` generated from the action registry (`features/editor/actions.ts`): File (Home, New, Open…, Save, Save As…, Project settings…, Exit via the unsaved prompt), Edit (named Undo/Redo, History panel), View, Help; disabled states; Vitest tests; manual check in `pnpm dev` on Windows pending | done |
| F0.06 | Default keyboard shortcuts for all common actions | Every existing action that needs one has a shortcut in the registry: Ctrl+N/O/S/Shift+S, Ctrl+Z, Ctrl+Shift+Z/Ctrl+Y, `?`/Ctrl+/; ignored in text fields and overlays; playback/edit shortcuts (Space, J/K/L, S, Delete, arrows) are registered with their features; Vitest tests; manual check in `pnpm dev` on Windows pending | done |
| F0.07 | Keyboard shortcut reference panel | `ShortcutsDialog` (`?`, Ctrl+/, View/Help menu) generated from the registry, grouped by menu; hides the native preview while open; Vitest tests; manual check in `pnpm dev` on Windows pending | done |
| F0.08 | Non-blocking notifications (toasts) and readable error dialogs | `Toaster` + `toastStore`: stacked bottom-right, info/success 4 s, errors 10 s (hover keeps), repeats merged with a count; every `run()`/`reportError` failure is an error toast with the `IpcError.kind` text, and "Details are in the log file." + **Open logs** when Rust logged it. `ErrorDialog` for failed open (File → Open, recent, double-click) and failed save (offers Save As…). A render error no handler caught shows `CrashScreen` with the error text and a reload instead of a blank window (`react-error-boundary` in `main.tsx`). Replaces the status-bar error line. Vitest: `stores/toastStore.test.ts`, `ipc/errors.test.ts`, `features/notifications/notifications.test.tsx`, `features/notifications/CrashScreen.test.tsx`, `fileActions.test.ts`. Manual check in `pnpm dev` on Windows pending | partial |
| F0.09 | Logging to a file in app data; "open logs folder" | Rust: rolling log files in app data, every failed command logged with kind + message, `open_logs_folder`. UI: Help → Open logs folder, **Open logs** on error toasts and the error dialog, log folder path in About; a failure (`unavailable`/`io`) is a toast. Vitest: `notifications.test.tsx`, `MainMenu.test.tsx`. Manual check in `pnpm dev` on Windows pending | partial |
| F0.10 | About dialog with version and third-party licence notices (FFmpeg LGPL notice, source offer) | LGPL compliance requirement. Help → About Cutframe (`features/about/AboutDialog.tsx`): version, build profile, commit, FFmpeg version + licence, log folder; Third-party licences tab from `licenses.json` generated by `pnpm gen:licenses` (own chunk, missing file shows a hint): FFmpeg notice, source offer, source/build-script URLs (copy, no external opener yet), searchable paged package list with licence text on expand; hides the native preview. Vitest: `licenses.test.ts`, `AboutDialog.test.tsx`. Manual check in `pnpm dev` on Windows pending | partial |
| F0.11 | Per-user NSIS installer, no admin rights | Hard constraint; `tauri.conf.json` `installMode: currentUser`; CI installs silently and smoke-tests | done |
| F0.12 | Automatic updates (check, download, install, restart) | Hard constraint; no Authenticode signing by design (private use, ADR-0001 amendment). Rust: `checkForUpdate` / `installUpdate` / `restartApp` + `update-progress` (`tauri-plugin-updater`, passive NSIS). UI (`features/updater/`): silent check after startup, Help → Check for updates… (up-to-date / error toast), non-modal prompt in the toast corner with version, expandable notes, Update / Later, progress bar (percent or bytes), Restart to update behind the unsaved-changes prompt, failure reason + Retry. Vitest: `features/updater/updater.test.tsx`. Signing key and secrets set, v0.2.0 published with `latest.json`. Missing: the end-to-end update (installed v0.2.0 → v0.5.0) is not manually tested yet | partial |
| F0.13 | GPU / hardware-acceleration capability detection with graceful fallback | Adapter, backend, device type, driver, WARP and fallback reason reported (Preferences → Performance, status-bar warning icon with tooltip); runtime device loss recovers on hardware, then WARP, then `unavailable`, with a status-bar notice (`features/editor/gpuNotice.ts`, tests). Missing: hardware decode/encode detection (arrives with FFmpeg; shown as "Not detected in this version"). Manual `dxcap -forcetdr` check on Windows pending | partial |
| F0.14 | Single-instance handling (opening a project file focuses the running app) | `tauri-plugin-single-instance` forwards the path (`openFileRequested`); the UI opens it through `fileActions.openPath` (unsaved prompt, ignored during another file action); cold start: `takeLaunchPath` before the recovery check (Vitest: `ipc/projectSync.test.ts`, `fileActions.test.ts`). Manual check on Windows (installed build: closed / open clean / dirty / minimised) pending | partial |
| F0.15 | File association for the project file extension | NSIS `fileAssociations` for `.cutframe` (per-user, HKCU), CI install/uninstall registry checks, config test against `PROJECT_FILE_EXTENSION`; the launch path is opened at startup. Manual double-click check on Windows pending | partial |

### Projects

| ID | Feature | Notes | Status |
|---|---|---|---|
| F0.16 | Home screen: create project, recent projects (cover thumbnail, name, duration, last modified) | Design `home-screen.md`. The app starts on Home (`features/home/`) unless launched with a project file; New project, Open…, grid of recent projects (`listRecentProjects`, newest first, cap 30, never pruned) with the cover from `media://cover/<hash>` (placeholder on 404), name, `M:SS`/`H:MM:SS` duration and modified date; a moved or deleted file shows **Missing** with only *Remove from list*. File → Home closes the project behind the unsaved prompt; Home unmounts the native preview; window title `Cutframe`. Rust tests (`recent.rs`, cover route) + Vitest (`HomeScreen.test.tsx`, `recent.test.ts`, `projectSync.test.ts`, `fileActions.test.ts`). E2E (0490): `e2e/specs/01-project-lifecycle` passes on Windows (`pnpm e2e`) | done |
| F0.17 | Create a new project with default settings | `new_project` command (history cleared, clean); File > New / Ctrl+N with the unsaved-changes prompt (`ui/src/features/project/fileActions.ts`, Vitest). Manual check in `pnpm dev` on Windows done 2026-11-22 | done |
| F0.18 | Project settings: canvas resolution, aspect ratio, frame rate | Changing them later must not break the timeline; `set_project_settings` is one undo entry and keeps clip flicks bit-exact (app-core proptest); File > Project settings… dialog: presets 16:9 / 4K / 9:16 Shorts / 1:1 or custom even 16-8192, rational frame rates incl. 23.976 and 29.97, derived aspect ratio (`ProjectSettingsDialog.tsx`, `settings.ts`, Vitest). Manual check in `pnpm dev` on Windows done 2026-11-22 | done |
| F0.19 | Save project (explicit save + Save As) | ADR-0002: atomic save (temp + rename, `.v<N>.bak`); `save_project` / `save_project_as`; File > Save / Save As…, Ctrl+S / Ctrl+Shift+S, native save dialog filtered to `.cutframe` (default name = project name), Save without a file runs Save As; dirty `*` in the window title. Manual save → quit → open check in `pnpm dev` on Windows done 2026-11-22 | done |
| F0.20 | Open project from file and from the recent list | `open_project` (load → migrate → validate; failed open changes nothing, errors translated by `IpcError.kind`); File > Open… / Ctrl+O with native dialog and unsaved prompt. Manual check in `pnpm dev` on Windows done 2026-11-22. Recent list (task 0120): successful opens and saves are recorded in app-data `recent.json`; one click on a Home card opens it (`fileActions.openPath`), a missing file then shows as Missing (Vitest); manual check on Windows pending | done |
| F0.21 | Autosave at a configurable interval | Background `autosave` thread writes the committed state to app-data `recovery/` while dirty, never over the project file; interval 15–3600 s (default 60 s) or off in Preferences → General (`setPreferences` → `SetInterval`) | done |
| F0.22 | Crash recovery: offer to restore the last autosave | `listRecovery`/`restoreRecovery`/`discardRecovery` + startup "Recover unsaved work" dialog (Restore behind the unsaved prompt, Discard, Later); Rust + Vitest tests; manual kill test on Windows pending | done |
| F0.23 | Rename / duplicate / delete project from the home screen | Card menu (right-click and `⋯`): Open, Rename… (dialog, renames the file and the name inside; conflicts explained), Duplicate (`<name> copy`, `(2)` on collision, new project id), Show in Explorer, Delete… (confirmation, Recycle Bin via `trash`), Remove from list; the list is fetched again after every action; none is an undo step (files, not the model). Rust tempdir tests + Vitest (`HomeScreen.test.tsx`, `recent.test.ts`). Manual check on Windows pending (Recycle Bin restore) | done |
| F0.24 | Project-file schema version and forward migrations | ADR; `schemaVersion` + `migrate()` chain, v1 fixture test, rejects newer files; ADR-0002 Proposed | done |
| F0.25 | Detect missing media on open; relink dialog (single file and whole folder) | Backend done (0240): save writes `path.relative`, open/restore resolve relative-then-absolute, background `checkingMedia` job sets `MediaView.status` online/offline/changed, a preview generator that finds the file gone sets offline; `relinkMedia` (mismatch flow, `kindMismatch`) and `relinkMediaFolder` (hash match, same name first, one `relinkMedia` undo step) with Rust tests incl. a moved-folder end-to-end test. UI (0240): Missing/Changed badges on grid and list items (offline thumbnails dimmed), an "N files missing" notice in the media panel with Relink…, a context-menu Relink… entry, and a relink dialog (`features/media-bin/RelinkDialog.tsx`, `relinkStore.ts`): Locate… per item, "Use as it is now" for changed files, Search folder… with progress, Cancel and relinked/not-found results, and the content-mismatch question; `checkingMedia` runs as a quiet background job; previews retry when an item comes back online; Vitest unit and component tests. E2E (0490): `e2e/specs/02-import-relink` passes on Windows (`pnpm e2e`) (Relink of a moved file) | done |
| F0.26 | Unsaved-changes prompt on close | Dirty = history position differs from the saved one; Rust stops the close and emits `quit-requested`, the UI asks Save / Don't save / Cancel (Save chains into Save As; a cancelled or failed save keeps the window open), then `confirm_close`; the same prompt guards New and Open (`fileActions.ts`, `UnsavedChangesDialog.tsx`, Vitest). Manual check in `pnpm dev` on Windows done 2026-11-22 | done |

### Edit history

| ID | Feature | Notes | Status |
|---|---|---|---|
| F0.27 | Undo / redo for every model change (Ctrl+Z / Ctrl+Shift+Z / Ctrl+Y) | Architecture rule 1; All 4 commands undoable (`Document`), history cap 500; Ctrl+Z / Ctrl+Shift+Z / Ctrl+Y and top-bar buttons | done |
| F0.28 | Continuous gestures (drag, slider) coalesce into one undo step | `Batch` + gestures (`EditPhase`, `cancel_gesture`) in `app-core`, UI gesture helper (task 0006); new drags must use it | done |
| F0.29 | Multi-step operations are one atomic transaction | `Batch` command in `app-core` (task 0006) | done |
| F0.30 | Undo/redo menu items show the action name | Edit menu items and undo/redo tooltips show `undoLabel`/`redoLabel` | done |
| F0.31 | History panel (list of steps, jump back) | `HistoryPanel` under the inspector (Edit/View → History panel): start row + translated entries, applied/undone styling, click → one `jumpToHistory`; `app-core` tests for jump = N undo/redo, Vitest tests for row mapping and jump index; manual check in `pnpm dev` on Windows pending | done |

### Preferences and storage

| ID | Feature | Notes | Status |
|---|---|---|---|
| F0.32 | Preferences dialog (general, editing defaults, performance, cache, shortcuts) | Edit → Preferences… (Ctrl+,): General, Editing, Performance (read-only GPU report), Cache, Shortcuts (opens the shortcut reference; rebinding is a non-goal). Save sends the full object; a rejected field stays open and marked. Hides the native preview. Vitest: `features/preferences/*.test.ts(x)`. E2E (0490): `e2e/specs/08-preferences-locale` passes on Windows (`pnpm e2e`) covers the language setting; the other tabs are not manually tested | done |
| F0.33 | Default image duration, default transition duration | Stored in `preferences.json` as flicks (0.1–600 s, 0.1–10 s), edited in Preferences → Editing; read by the later tasks that add images and transitions | done |
| F0.34 | Cache location and size; "clear cache" | Folder, size (exact 64-bit, `formatBytes`), Change… (native folder picker), Use default folder and Clear cache (with confirmation) wired in Preferences → Cache; only `cutframe-cache/` is ever deleted. Media previews (0230) live in `<cache root>\media\v1` and follow a folder change or Clear cache at once. Missing: proxies (later); timing `clear_cache` on a full cache on Windows (preferences design §5: a job if > 100 ms) | partial |
| F0.35 | UI language setting (English first, Polish later) | `language` preference (`system` / `en` / `pl`, preferences v2) with a selector in Preferences → General; `system` follows the Windows display language; a change applies after a restart (toast) | done |

---

## Tier 1 — Core editing (MVP)

### Media import

| ID | Feature | Notes | Status |
|---|---|---|---|
| F1.01 | Import video, audio and images via file dialog (multi-select) | Backend (0220): `import_media_dialog(filterLabel)` opens the native multi-select dialog from Rust and starts an import job; one undo step `importMedia`; tests in `src-tauri/src/import.rs`. UI: Import button in the media panel and Ctrl+I (`features/media-bin/importActions.ts`, shortcut registry), progress bar with Cancel/Esc from job events (`stores/importStore.ts`, Vitest), plain media list. Needs manual verification in `pnpm dev` on Windows | partial |
| F1.02 | Drag and drop files from the OS into the media panel | Backend (0220): `import_media(paths)` takes files and folders (recursive, `MEDIA_EXTENSIONS` only, max `MAX_IMPORT_FILES`). UI: media panel is the drop target via `getCurrentWebview().onDragDropEvent` with a hover highlight, hit-tested in CSS px (`features/media-bin/useFileDrop.ts`, `dropTarget.ts`, Vitest incl. a mocked drop); `dragDropEnabled` set in `tauri.conf.json`. Needs manual verification in `pnpm dev` on Windows | partial |
| F1.03 | Drag and drop files from the OS directly onto the timeline | UI (0260): Explorer drop on the timeline (`useFileDrop` with the drop point) imports the files (one `importMedia` step), waits for the job report (`importPathsForPlacement`), then adds the added or already-imported media at the drop position with `addClips` (one step; falls back to append when the spot does not fit). Missing: manual check in `pnpm dev` on Windows | partial |
| F1.04 | Video containers: MP4, MOV, MKV, WebM, AVI, M4V | Probe tests for MP4, MOV, MKV, WebM (no container duration), AVI, M4V, MPEG-PS (`crates/engine/tests/media_formats.rs`). Missing: UI import path | partial |
| F1.05 | Video codecs (decode): H.264, HEVC, VP8/VP9, AV1, ProRes, MPEG-2/4, MJPEG | Decoders are LGPL-safe. Probe decodes the first frame of H.264, HEVC, VP8, VP9, AV1 (dav1d), ProRes, MPEG-2, MPEG-4, MJPEG in tests. Missing: playback decode (0310+) | partial |
| F1.06 | Audio formats: MP3, WAV, AAC/M4A, FLAC, OGG/Opus | Probe tests for all five (codec, sample rate, channels, duration); multi-track files list every stream, default first. Missing: UI, audio playback | partial |
| F1.07 | Image formats: JPG, PNG, WebP, BMP, TIFF, GIF (animated) | Probe tests: stills are `image` (no duration), animated GIF is `video`; animated WebP imports as a still (FFmpeg 7.1). Posters for every image format (0230, tests). Missing: UI | partial |
| F1.08 | HEIC/HEIF photos (phone pictures) | Supported, no libheif: FFmpeg 7.1 exposes phone tile grids as a stream group; the probe reports the grid size, decodes a tile and reads `irot` itself (`engine/src/media/heif.rs`; self-made grid fixture). Tile composition: `engine::media::still::decode_tile_grid` (0230) stitches and crops the grid for posters; 0320 reuses it for image clips. Missing: a check with a real phone HEIC on Windows, UI | partial |
| F1.09 | Media probing: duration, resolution, frame rate, codec, audio channels/sample rate | `engine::media::probe` fills `MediaInfo` (plus pixel format, bit depth, colour, HDR/Dolby Vision metadata); shown in `MediaView`. Missing: UI list | partial |
| F1.10 | Rotation metadata honoured (portrait phone videos) | Probe reads the display matrix (video), EXIF orientation (JPEG) and `irot` (HEIC); `display_size()` is upright; tests. Posters and filmstrips are upright (0230, fixture tests). Missing: the render graph (0310) | partial |
| F1.11 | Variable frame rate sources play and cut correctly | Timing from timestamps (`Time::from_ticks`), sample-and-hold rule `engine::media::decode::frame_index_at`, VFR fixture test. Missing: playback and cutting (0250, 0310+) | partial |
| F1.12 | Non-square pixel aspect ratio and anamorphic sources displayed correctly | Probe records `sampleAspect`; `display_size()` corrects the width (MPEG-2 4:3 SAR fixture); posters and filmstrips use it (0230). Missing: render graph (0310) | partial |
| F1.13 | Corrupt / unsupported files rejected with a clear message | Per-file `MediaErrorKind` in `media-job-report` (`damaged`, `unsupportedFormat`, `unsupportedCodec`, ...); truncated, random, text and empty files tested. UI: result toast in the media panel with added / already imported / failed counts and per-file translated reasons (`importSummary.ts`, `i18n` keys per `MediaErrorKind`, Vitest). Needs manual verification in `pnpm dev` on Windows | partial |

### Media panel

| ID | Feature | Notes | Status |
|---|---|---|---|
| F1.14 | Grid of media with thumbnail, name, duration, type icon | Backend (0230): `media://…/poster/<id>?v=` (JPEG, long side `POSTER_LONG_SIDE` 320, upright: rotation, pixel aspect, HEIC grids stitched, HDR tone-mapped) through a bounded handler pool, disk cache and in-flight map (`src-tauri/src/protocol.rs`, `previews.rs`, `engine::media::previews`; fixture tests). UI (0230): grid in `ui/src/features/media-bin/` (`MediaBrowser`, `MediaItem`, `Thumbnail`): lazy poster `<img>` with `?v=`, name, duration, type icon, HDR badge (`dolbyVisionOnly` warned), audio items draw the waveform on a canvas; `503` retried with backoff, `500`/`404` show a placeholder (`ipc/media.ts`); Vitest unit + component tests. E2E (0490): `e2e/specs/02-import-relink` passes on Windows (`pnpm e2e`) (posters load for the fixture media) | done |
| F1.15 | List view alternative | Backend data ready (`MediaView`: name, path, duration, size, codec, audio). UI (0230): grid/list toggle in the panel toolbar, remembered in `uiStore` for the session; list rows show a small thumbnail, name and kind · duration · size; component test. Missing: manual check on Windows | partial |
| F1.16 | Hover-scrub thumbnail preview (skimming) | Backend (0230): `MediaView.filmstrip` layout + `media://…/filmstrip/<id>?tile=<n>&v=` (JPEG strips of 32 frames, `frameWidth x 96`, upright, keyframe-based with forward decode for long GOPs; tests). UI (0230): pointer x → frame → tile + CSS sprite offset over the poster (`features/media-bin/skim.ts`, unit tests; no decoding in the UI), only the hovered item re-renders and only when the frame changes. Missing: manual check on Windows | partial |
| F1.17 | Preview a media item in the player before adding it | 0340: double-click, Enter or "Preview in player" in the media bin plays that media alone (`setPlaybackTarget`, a one-clip source project with its own frame rate and default audio stream); "Previewing <name>" bar, media timecode, Escape / "Back to timeline" restores the timeline playhead. Missing: manual check in `pnpm dev` | partial |
| F1.18 | "Used in timeline" badge | Backend (0260): `MediaView.usedBy` counts clips. UI (0260): badge with the clip count on grid tiles and list rows (`MediaItem.tsx`); component test. Missing: manual check on Windows | partial |
| F1.19 | Sort and filter (type, name, date, duration) | View logic in the UI over `ProjectState.media` (design §7); no backend work. UI (0230): sort by date added (import order), name (natural, case-insensitive), duration, type, ascending/descending; filter by kinds; remembered in `uiStore`; pure `browseMedia` (`features/media-bin/browse.ts`) with Vitest tests. Missing: manual check on Windows | partial |
| F1.20 | Search by name | UI (0230): search box in the media panel toolbar (case-insensitive substring of the file name, `useDeferredValue`, Esc clears), combined with sort and filter in `browseMedia`; unit and component tests. Missing: manual check on Windows | partial |
| F1.21 | Remove media from project (with warning if used) | Backend (0230): `RemoveMedia` (one undo step `removeMedia`, restores positions; refuses `MediaInUse`, structured for clips from 0260) + `remove_media`; unit and property tests. UI (0230): multi-select (click, Ctrl/Shift-click, arrows, Ctrl+A), Delete key or context menu → confirmation dialog (hides the native preview) → one `removeMedia`; component tests. UI (0260): the confirmation warns "Used in N clips on the timeline; they will be removed too" when `usedBy > 0` (Rust removes the clips in the same step). Missing: manual check on Windows | partial |
| F1.22 | Show in file explorer | Backend (0230): `reveal_media(id)` opens Explorer with the file selected (`tauri-plugin-opener` `reveal_item_in_dir`, called from Rust only). UI (0230): "Show in Explorer" in the media item context menu (one item selected), errors in the status bar; component test. Missing: manual check on Windows | partial |
| F1.23 | Background thumbnail and waveform generation with progress | Backend (0230): background job `generatingPreviews` after import and open (posters, then waveforms, then filmstrip tiles; skips cached and removed media; `job-progress`/`job-finished`), content-keyed cache under `<cache folder preference>\cutframe-cache\media\v1` (atomic writes, old versions deleted, 2 GiB LRU eviction); waveform `media://…/waveform/<id>?v=` (`CFWF`, 100 buckets/s). Tests for generators, cache, routes, shared generation. UI (0230): slim progress row at the bottom of the media panel for `generatingPreviews` jobs (no Cancel, no result toast; `isBackgroundJob` in `importStore`), posters and waveforms fill in as they are generated; waveform parser tests. Missing: the 100-file responsiveness check on Windows | partial |

### Timeline

| ID | Feature | Notes | Status |
|---|---|---|---|
| F1.24 | Timeline with a main video track | Backend (0260): `Project.mainTrack`/`magnetic`, main track cannot be removed. UI (0260): main lane drawn in its own colour with an accent bar, "Main" badge in its header and no remove button; lock icon on locked tracks. Missing: manual check on Windows | partial |
| F1.25 | Add media to the timeline (drag, "+" button, append at end, insert at playhead) | Backend (0260): `addClips` (append / insert / drop, one undo step). UI (0260): pointer-event drag from the media panel (no HTML5 DnD) with a ghost clip on the canvas: insertion at the nearest boundary on the magnetic main track, snapped (8 px to clip edges, playhead, 0; Alt disables) and frame-rounded start elsewhere, red when it would overlap; `+` button on media items (Alt: insert at playhead) and "Add to timeline" / "Insert at playhead" in the context menu; colour clips drawn in their colour, clips of offline media hatched with "Media offline". Pure `drop.ts` / `snapping.ts` with Vitest tests, drag component tests. Mixed video + audio-only selections can be added with `+` but not dropped on one track. E2E (0490): `e2e/specs/01-project-lifecycle` passes on Windows (`pnpm e2e`), `03-timeline-editing` cover the `+` button. Missing: manual check of drag from the media panel | partial |
| F1.26 | Overlay video tracks above the main track (picture-in-picture) | Backend (0260): overlay section above the main track, followers of main-track ripples. UI (0260): dropping video near a track edge or on a track it does not fit creates a new overlay track (insertion line preview, index clamped into the overlay section). No compositing yet | partial |
| F1.27 | Audio tracks below the main track | Backend (0260): audio section below the main track; audio-only media appends to the first unlocked audio track. UI (0260): audio drops go to audio tracks or a new track in the audio section. No audio playback yet | partial |
| F1.28 | Tracks created automatically when dropping onto empty space; empty tracks removed | Backend (0260): `drop` on a new track, emptied tracks removed on commit. UI (0260): drop below the tracks or near a track edge shows an insertion line and creates the track in the same undo step. Missing: manual check on Windows | partial |
| F1.29 | Time ruler with adaptive timecode labels | Flicks internally; `renderer.ts` `drawRuler` with adaptive step | done |
| F1.30 | Playhead; click/drag on ruler and tracks to seek | Click/drag on the ruler seeks; playhead is UI-only (`playheadStore`). Since 0270 a press on the lanes selects or starts a marquee instead (timeline design §12.2) | done |
| F1.31 | Auto-scroll timeline to follow the playhead during playback | 0330: page-style jumps while playing, forward and reverse (`autoScroll.ts`), held off during a drag and 1.5 s after a wheel scroll or zoom; Vitest incl. a 120 s run that stays in view. Missing: manual check in `pnpm dev` | partial |
| F1.32 | Zoom (Ctrl+wheel, slider, zoom-to-fit) | UI (0300): Ctrl+wheel zooms around the cursor; toolbar zoom slider (logarithmic over the zoom limits) with zoom in/out buttons and `+`/`-`, anchored at the playhead while it is visible (else the middle); zoom to fit (toolbar, View menu, Shift+Z) shows 0 to the timeline end. View state in `timelineViewStore`; `zoomTo`, `zoomAnchor`, `zoomToFit`, slider mapping in `geometry.ts` (Vitest). Missing: manual check and the 60 fps measurement (200 clips, iGPU, release build) on Windows | partial |
| F1.33 | Horizontal and vertical scroll | Shift/horizontal wheel scrolls time, vertical wheel scrolls tracks | done |
| F1.34 | Filmstrip thumbnails on video clips | UI (0300): canvas filmstrip from `media://` filmstrip tiles for the clip's source range (`sourceIn .. sourceIn + duration`), one frame slot per frame width, visible slots only; tiles decoded with `createImageBitmap` off the draw path into a bounded LRU cache (128 MB) keyed by media + `previewVersion` + tile, `503` retried with backoff; offline media keeps the hatched placeholder; a shade keeps the labels readable (`clipVisuals.ts`, `productCache.ts`, Vitest). Missing: image clips show no picture yet, manual check and the 60 fps measurement on Windows | partial |
| F1.35 | Waveforms on audio clips and on video clips with audio | UI (0300): canvas waveform from the `media://` waveform for the clip's source range, filling audio clips and in a strip under the filmstrip on video clips that still play their sound (not after detach audio); zoom levels built once per waveform so drawing reads about one bucket per pixel, all bars in one path; bounded cache (48 MB) keyed by media + `previewVersion` (`clipVisuals.ts`, Vitest). Missing: clip volume is not reflected in the bar height, manual check and the 60 fps measurement on Windows | partial |
| F1.36 | Clip label (name, duration, speed badge, effect badges) | UI (0270): `renderer.ts` `drawClips` draws the name and the length (`formatClipDuration`, Vitest), plus the offline note. Missing: speed and effect badges (no speed or effects yet), manual check on Windows | partial |
| F1.37 | Select a clip; multi-select with Ctrl/Shift; marquee (rubber-band) selection | UI (0270): UI-only `selectionStore` (pruned on `project-changed`); click selects the link group, Shift adds, Ctrl toggles, a drag on empty lane space draws a marquee (Ctrl/Shift add to the selection; locked tracks skipped). Pure rules in `selection.ts`/`hitTest.ts`, wiring in `pointer.ts`, all with Vitest. Missing: manual check on Windows | partial |
| F1.38 | Select all (Ctrl+A); deselect (Esc) | UI (0270): `select-all` / `deselect` in the action registry (Edit menu, shortcut panel); Ctrl+A selects every clip on unlocked tracks; Escape that cancels a drag does not also deselect. Vitest in `shortcuts.test.ts`. Missing: manual check on Windows | partial |
| F1.39 | Move clips by drag within and between tracks | Backend (0270): `moveClips` gesture (anchor + absolute start + `TrackTarget`, overlap rejected, magnetic main reorders, followers). UI (0270): drag past 3 px sends `update` per frame and one `commit` (one undo step), Escape/blur/lost capture cancel; vertical moves to a same-kind unlocked track or a new track near a track edge; group start clamped at 0; a rejected spot shows a blocked cursor and pointer-up commits the last accepted position (`editDrag.ts`, `pointer.ts`, Vitest). E2E (0490): `e2e/specs/03-timeline-editing` passes on Windows (`pnpm e2e`) (drag move). Missing: auto-scroll at the canvas edges | partial |
| F1.40 | Trim start/end by dragging clip edges, limited by source length | Backend (0270): `trimClip` gesture, clamped to the source range, one frame, neighbours and linked edges. UI (0270): 6 px edge zones (a third of narrow clips) with a resize cursor; the edge time is absolute, on the frame grid and snapped (`editDrag.ts`, `pointer.ts`, Vitest). E2E (0490): `e2e/specs/03-timeline-editing` passes on Windows (`pnpm e2e`) | done |
| F1.41 | Split at playhead (Ctrl+B) — selected clip or all tracks | Backend (0280): `splitClips` splits the listed clips and their linked members, or with none every clip under the playhead on unlocked tracks; both halves at least one frame, right halves share a new link (`cut.rs` tests, sequence property tests). UI (0280): Ctrl+B, Edit menu and toolbar scissors; the right halves are selected (`editActions.ts`, Vitest). E2E (0490): `e2e/specs/03-timeline-editing` passes on Windows (`pnpm e2e`) | done |
| F1.42 | Delete clip (leaves gap on overlay tracks) | Backend (0280): `deleteClips` with `ripple: false` leaves a gap on overlay and audio tracks, closes it on the magnetic main track, followers move and emptied tracks are removed. UI (0280): Delete, Edit menu and toolbar button on the selection; ignored in text fields and while focus is in the media bin (where Delete removes media) (`shortcuts.ts` scope, Vitest). E2E (0490): `e2e/specs/03-timeline-editing` passes on Windows (`pnpm e2e`) | done |
| F1.43 | Ripple delete (closes the gap) | Backend (0280): `deleteClips` with `ripple: true` closes the deleted spans on each affected track, moves linked members, and on the main track deletes the followers entirely inside a removed clip (property tests keep follower offsets and locked tracks). UI (0280): Shift+Delete and Edit menu (Vitest). Missing: manual check on Windows | partial |
| F1.44 | Magnetic main track (no gaps; clips reorder by drag) with on/off toggle | Backend (0260/0270/0280): main-track repack, insertion-index moves (`moveClips`), `setMagnetic` (on repacks in one undo step, off only clears the flag). UI (0280): toolbar toggle and Edit → Magnetic main track (checked from `ProjectView.magnetic`). E2E (0490): `e2e/specs/03-timeline-editing` passes on Windows (`pnpm e2e`) (toggle off) | done |
| F1.45 | Snapping to playhead, clip edges, markers, with on/off toggle | UI (0270): `snapping.ts` + `editDrag.ts`: 8 px threshold at any zoom, targets 0, playhead and clip edges (not the dragged clips or their linked members), frame grid, Alt bypasses; dashed snap line; toolbar toggle kept in `localStorage` (also applies to media drops). Missing: markers (task 0630), manual check on Windows | partial |
| F1.46 | Copy / cut / paste / duplicate clips | Backend (0280): Rust-side clip clipboard in the session (`copyClips` no history, `cutClips` one step, `pasteClips` at the playhead onto the original or new tracks, `duplicateClips` after the selection), cleared on new/open/restore (`clipboard.rs` tests). UI (0280): Ctrl+C/X/V/D and Edit menu; pasted and duplicated clips are selected; an empty clipboard shows the error toast; ignored while focus is in the media bin (Vitest). Missing: manual check on Windows | partial |
| F1.47 | Trim to playhead: delete left / delete right of playhead (Q / W) | Backend (0280): `trimToPlayhead` (`left`/`right`) on the selected clips or the main-track clip under the playhead, with `trimClip`'s clamping, ripple and following. UI (0280): Q / W and Edit menu; after Q on the magnetic main track the playhead moves to the trimmed clip's start (`playheadAfterTrimLeft`, Vitest). Missing: manual check on Windows | partial |
| F1.48 | Select and delete a gap | Backend (0280): `deleteGap(track, at)` closes the gap before the first clip or between two clips, moving linked members and followers. UI (0280): a click on empty space between clips on an unlocked track selects the gap (dashed highlight on the canvas, kept in `selectionStore`, dropped on `project-changed` once it no longer exists); Delete / Shift+Delete close it (`gap.ts`, `pointer.ts`, Vitest). Missing: manual check on Windows | partial |
| F1.49 | Linked video + audio of the same source move/trim together; link on/off toggle | Backend (0270/0280/0290): link expansion in move/trim/split/delete; `linkClips` / `unlinkClips` (one step each). UI (0290): link toggle in the Edit menu, timeline toolbar and clip context menu ("Link clips" for 2+ unlinked clips on different tracks, "Unlink clips" for a selection holding a linked clip; no shortcut, the design gives none); linked clips show a link marker on the canvas (`linking.ts`, Vitest). Missing: manual check on Windows | partial |
| F1.50 | Detach audio from a video clip onto its own track | Backend (0290): `detachAudio` creates linked audio clips on the first free unlocked audio track or a new one. UI (0290): Edit menu and clip context menu, enabled for video-track media clips that still have sound; the new audio clips are selected (`canDetachAudio`, Vitest). Missing: playback of the clip's own sound (render graph task 0320), manual check on Windows | partial |
| F1.51 | Replace clip media while keeping position, duration and effects | Backend (0290): `replaceClipMedia` keeps start, duration, link and props. UI (0290): clip context menu → "Replace media…" opens a picker of the media-panel items that fit the track and are at least as long as the clip (`replacementMedia`, Vitest); errors show as the usual toast. Missing: manual check on Windows | partial |
| F1.52 | Track controls: mute, hide, lock | Backend (0260/0290): `setTrackFlag` (muted/hidden/locked); locked tracks reject direct edits and never follow the main track. UI (0290): header toggles (mute on video and audio tracks, hide on video and text tracks, lock on all) with pressed state, the same toggles in the track context menu; a muted audio track or a hidden visual track is drawn dimmed (`tracks.ts`, Vitest). Missing: preview and export do not honour mute/hide yet (render graph task 0320), manual check on Windows | partial |
| F1.53 | Reorder tracks | Backend (0290): `moveTrack` within the track's section (overlays / audio; the main track never moves). UI (0290): drag a track header (insertion line, one `moveTrack` on drop, Escape / blur cancel; the main track's header is not draggable) and Move track up/down in the track context menu (`trackDropAt`, `moveRange`, Vitest). Missing: manual check on Windows | partial |
| F1.54 | Frame-step (Left/Right), jump to previous/next edit (Up/Down), go to start/end (Home/End) | UI (0300): action registry (View menu, shortcut reference): Left/Right one frame and Shift+Left/Right ten frames on the project frame grid, Up/Down to the previous/next clip boundary on any track (plus 0 and the timeline end), Home to 0, End to the last frame (playback design §2); the timeline scrolls the new playhead into view; timeline-scoped, so the arrows still move the focus in the media bin, and ignored in text fields and a focused slider (`navigation.ts`, `navActions.ts`, Vitest). Seeks the UI playhead (`setPlayhead`) until playback (0330) adds the seek command. Missing: manual check on Windows | partial |
| F1.55 | Hover preview: skimming the timeline shows that frame in the preview, with on/off toggle | 0340: `setSkim` at most once per frame while paused (no sound, no tick), cleared on leave, press and play; toggle in the toolbar and View menu (saved). Missing: manual check in `pnpm dev` | partial |
| F1.56 | Right-click context menu on clips and tracks | UI (0290): clip menu (split, cut, copy, paste, duplicate, link/unlink, detach audio, replace media…, delete, ripple delete; right-clicking an unselected clip selects it with its link group first), lane menu (paste, split, select all), track header menu (mute/hide/lock, move up/down, delete track); entries come from the action registry, menus hide the native preview while open (`menus.ts`, Vitest). Missing: manual check on Windows | partial |
| F1.57 | Timeline length = end of last clip; project duration shown | `Project::duration()`, shown in the inspector | done |

### Preview

| ID | Feature | Notes | Status |
|---|---|---|---|
| F1.58 | Real-time playback of the composed timeline with audio/video sync | 0320: shared render graph at the playhead. 0330: Rust transport, `audio-feeder` + cpal + real-time callback (0 allocations under a counting allocator), audio device as master clock, vsync-paced frame choice, lookahead scheduler with A/B readers. Iris Xe, release harness: 10 min 1080p30 two-track 0/18,000 dropped, max A/V offset 26.5 ms, 0 underruns; 4K30 HEVC 10-bit HLG + overlay 0/1,800 dropped (`playback.md` "As built"). Missing: manual check in `pnpm dev` | partial |
| F1.59 | Play/pause (Space), current/total timecode display | 0330: Space and the Play button call `togglePlayback` (play from 0 at the end); a Play-from-start button beside it (Shift+Space, action `play-from-start`) seeks to the start, then plays when paused; "current / total" timecode in the transport bar, updated from ticks without React re-renders; Space to sound 128–196 ms. E2E (0490): `e2e/specs/06-playback` passes on Windows (`pnpm e2e`) | done |
| F1.60 | Dropped-frame handling: audio is the master clock, video skips | 0330: the frame is chosen from the audio clock each vsync; late frames are skipped, never waited for; skipped + late frames counted into `playback-tick.droppedFrames` and the present-rate log; status-bar indicator while playing; an underrun freezes the clock. Missing: manual check in `pnpm dev` | partial |
| F1.61 | Preview quality setting (full / half / quarter resolution) | 0340: `setPreviewQuality`, composite at on-screen size ÷ 1/2/4 (never above the canvas); dropdown and View menu, saved; switching during playback restarts no reader (WARP test). Missing: manual check in `pnpm dev` | partial |
| F1.62 | Preview fit/zoom levels | 0340: Fit and 25/50/100/200/400 % with pan (`setPreviewView`, black outside the canvas), zoom dropdown, Ctrl+=/-/0 and Ctrl+wheel, drag to pan when zoomed; WARP pixel checks. Missing: manual check in `pnpm dev` | partial |
| F1.63 | Full-screen preview | 0340: F / button / View menu put the main window in full screen with the preview filling the webview; Escape leaves, Space plays; the child window follows the reported rect. Missing: manual check in `pnpm dev` | partial |
| F1.64 | Direct manipulation in the preview: drag to move, corner handles to scale, handle to rotate | 0360: the engine publishes the paused frame's layout and draws outline, corner and rotation handles in the present pass (never in export); the UI drags as one `setClipProperty` gesture each (move with Shift axis lock, uniform or free scale, rotation with 15° snapping), Escape cancels; layout math, WARP overlay pixel test and Vitest state machine tests. Not manually tested in `pnpm dev` (incl. pointer input passing through the native preview window). | partial |
| F1.65 | Selecting an element in the preview selects its clip on the timeline | 0360: a press selects the top-most layer (or keeps a selected one under the pointer) with its link group in the shared selection store; empty press clears. Not manually tested in `pnpm dev` (incl. pointer input passing through the native preview window). | partial |
| F1.66 | Snapping guides in the preview (centre, edges) | 0360: moves snap to the canvas edges and centre lines and to other layers' edges and centres within 6 CSS px (Alt disables); magenta guides drawn by the engine. Not manually tested in `pnpm dev` (incl. pointer input passing through the native preview window). | partial |
| F1.67 | Loop playback | 0330: `setLoop`, loop toggle in the transport bar and the View menu; the feeder and clock wrap from the end to 0 seamlessly (new epoch), lookahead wraps; simulation tests. Missing: manual check in `pnpm dev` | partial |
| F1.68 | J/K/L shuttle (reverse / pause / forward, repeated presses speed up) | 0330: `shuttle` with rates ±1/2/4/8 (pure state-machine tests); only 1x has sound; keyframes-only decode above 2x; reverse as a timed scrub. Missing: manual check in `pnpm dev` | partial |
| F1.69 | Audio scrubbing while dragging the playhead | 0330: a `scrub` seek pauses and plays an 80 ms grain with 5 ms fades, at most one per 40 ms (a newer grain cuts the old one off without a crossfade). Missing: manual check in `pnpm dev` | partial |
| F3.45 | Hardware-accelerated decoding (D3D11VA / D3D12VA on Windows) for HEVC, H.264, AV1 with software fallback | Moved from Tier 3 on 2026-11-22 (4K HEVC phone footage); ID kept. 0320: D3D12VA on wgpu's own device, frames sampled zero-copy as NV12/P010 (`engine::media::d3d12`, `media::readers`); per-stream fallback to download and then software, `CUTFRAME_HWDECODE=off`. Spike and ignored hardware tests: 4K60 HEVC Main 10, 4K30 H.264 and 4K60 AV1 10-bit zero-copy on the RTX 3070 Ti and the Iris Xe (driver 32.0.101.7092), 1–10 % of one core, matching software within the golden tolerance; every golden scene also renders in software (`render-graph.md` §5.4). Missing: manual scrub check in `pnpm dev` | partial |
| F3.31 | HDR sources (PQ/HLG, Rec.2020, Dolby Vision 8.x base layer) with tone mapping to SDR | Moved from Tier 3 on 2026-11-22 (phone records HDR); ID kept. Refinement: F3.30. 0320: BT.2390 EETF to 203-nit SDR white in the source-convert pass of the shared render graph (`convert.wgsl`), 10-bit kept to the tone map, `engine::color` reference with WARP shader-parity tests; posters use the same operator. Golden frames for the HLG (Dolby Vision 8.4) HEVC and PQ AV1 fixtures: natural colour, no grey wash, no clipping. Missing: manual check with a real iPhone HDR clip in `pnpm dev` | partial |

### Basic clip properties (inspector)

| ID | Feature | Notes | Status |
|---|---|---|---|
| F1.70 | Transform: position, scale, rotation | 0350: `position + R·S·F·local` about the layer centre in `build_plan`, affine layer pass shared by preview and export (byte-identical on WARP); inspector Transform section (position in canvas px, scale %, rotation °); golden frames. Multi-selection edits change only the edited field on each clip (field-level values, one undo step). E2E (0490): `e2e/specs/04-transform-preview` passes on Windows (`pnpm e2e`) (position and scale with preview readback, undo); rotation covered by golden frames | done |
| F1.71 | Non-uniform scale (lock/unlock aspect) | 0350: per-axis scale 1 %–10 000 % (negative mirrors), aspect lock in the inspector keeping the axis ratio; golden frame for non-uniform scale. Not manually tested in `pnpm dev`. | partial |
| F1.72 | Opacity | 0350: opacity multiplies the premultiplied layer; 0–100 % slider; golden frame. Not manually tested in `pnpm dev`. | partial |
| F1.73 | Flip horizontal / vertical; rotate 90° | 0350: flip in the layer's own axes before rotation; Flip H/V toggles and Rotate 90° in the inspector; golden frames. Not manually tested in `pnpm dev`. | partial |
| F1.74 | Crop (free and fixed ratios) with crop handles in the preview | 0350: crop insets applied before fit (UV sub-rect), inspector fields in % and 16:9 / 9:16 / 1:1 / 4:3 presets; golden frame. Missing: crop handles in the preview (not in 0360's scope). Not manually tested in `pnpm dev`. | partial |
| F1.75 | Fit / fill / stretch to canvas | 0350: Fit / Fill / Stretch of the cropped picture; inspector buttons; golden frames. Not manually tested in `pnpm dev`. | partial |
| F1.76 | Canvas background: colour, blur of the clip itself, image | 0350: `SetCanvasBackground` (gesture) and the background pass: colour, Blur (main-track clip with fill, separable Gaussian at quarter size), Image (fill); Canvas section in the project panel (colour picker + hex, blur slider, image grid); golden frames. Not manually tested in `pnpm dev`. | partial |
| F1.77 | Clip volume (percent / dB) | 0370: `setClipProperty(volume)` with gesture phases; inspector Audio section, 0–400 % slider with a dB readout; `mix_block` applies it per sample (ramped). Missing: manual check in `pnpm dev` | partial |
| F1.78 | Audio fade in / fade out | 0370: `setClipProperty(fadeIn/fadeOut)`, clamped per clip; inspector Audio section; linear fades in `mix_block` (tests across block boundaries). Missing: manual check in `pnpm dev` | partial |
| F1.79 | Constant speed change (e.g. 0.1×–100×) with duration updated | 0370: `Speed` percent 10–10000 on media sources, integer source mapping, `setClipSpeed` (gesture, links, magnetic repack, followers), schema v4; inspector Speed section (log slider, presets), timeline speed badge; video every frame up to 4× effective, keyframes above; audio silent above 4×. Iris Xe harness: 1080p30 at 2× / 0.5× / 4× 0 % dropped, A/V 21 ms; 4K30 HEVC at 2× 0.11 %. Missing: manual check in `pnpm dev` | partial |
| F1.80 | Preserve pitch when changing speed (toggle) | 0370: `AudioProps.preservePitch` (default on); per-voice `TimeStage` on FFmpeg `atempo` (pitch kept) or `asetrate` + `aresample` (not kept) on the feeder or export thread; 1 kHz sine at 2× stays 1000 Hz (2000 Hz without), sync within 5 ms, about 0.1–0.5 % of a core per voice. `atempo` is rough on music outside about 0.75×–1.5×. Missing: manual check in `pnpm dev` | partial |
| F1.81 | Reverse clip | 0370: `setClipReverse`; GOP-reverse reader mode (160 MB windows, at most 2 reverse readers, hardware frames downloaded); reversed audio in 1 s windows; golden frames and an export test (all reversed frames equal forward frames 59−n). Reverse 1080p30 plays with 0 dropped on the Iris Xe and RTX; 4K reverse preview is best effort (6–66 % late), export exact. Missing: manual check in `pnpm dev` | partial |
| F1.82 | Freeze frame (insert a still of the current frame) | 0370: `insertFreezeFrame` splits at the playhead frame and inserts a `ClipSource::Freeze` clip (exact frame on screen, rendered through the normal reader); Edit menu, clip context menu, Shift+F; freeze badge; golden frame. Missing: manual check in `pnpm dev` | partial |
| F1.83 | Default duration for still images; image duration change | 0370: images and freeze frames take the "Image and freeze-frame duration" preference, snapped to the frame grid; inspector Duration section for images, colour and freeze clips (trim of the end edge). Missing: manual check in `pnpm dev` | partial |
| F1.84 | Reset a property / reset all | 0350: `resetClipProperties` (listed keys or all, keyframes dropped, one undo entry); reset icon per row and Reset all (visual keys) in the Transform section. Not manually tested in `pnpm dev`. | partial |
| F1.85 | Numeric entry for every slider (type exact values) | 0350/0370: every inspector slider has a number field (Enter/blur commits, Escape discards) in the shared `SliderField`. Not manually tested in `pnpm dev`. | partial |

### Export

| ID | Feature | Notes | Status |
|---|---|---|---|
| F1.86 | Export dialog: file name, destination folder | 0390: export dialog (File → Export…, Ctrl+E) with presets YouTube 1080p / 4K / Shorts, file name (.mp4 added), folder with Browse… (last folder remembered), live summary and issues from `checkExport`, overwrite confirmation; preview hidden while open. E2E (0490): `e2e/specs/07-export` passes on Windows (`pnpm e2e`) | done |
| F1.87 | Resolution: 480p, 720p, 1080p, 2K, 4K (keeping project aspect) | 0390: project size, 480p, 720p, 1080p, 1440p ("2K"), 2160p, keeping the project aspect with even sizes (`export::plan`, unit tests). E2E (0490): `e2e/specs/07-export` passes on Windows (`pnpm e2e`) (1080p checked with ffprobe) | done |
| F1.88 | Frame rate: 24, 25, 30, 50, 60 fps | 0390: project rate (≤ 60) plus 24/25/30/50/60; the export retimes the snapshot (60 → 30 fps test). Missing: manual check in `pnpm dev` | partial |
| F1.89 | Bitrate: low / recommended / high / custom | 0390: YouTube bitrate table × low/recommended/high, custom 0.5–200 Mbps; estimated size in the summary. Missing: manual check in `pnpm dev` | partial |
| F1.90 | H.264 export in MP4 | 0390: H.264 High in MP4 (+faststart, BT.709 limited tags) via NVENC, QSV, AMF, Media Foundation hardware/software (OpenH264 opt-in only via `CUTFRAME_ENCODERS`, F28); WARP end-to-end golden export (PSNR-Y 51.9 dB), container and A/V checks; 1080p at 3.0× (OpenH264) to 6.5× (NVENC) real time. Missing: manual check in `pnpm dev` | partial |
| F1.91 | HEVC export in MP4 | 0390: HEVC Main in MP4 with the `hvc1` tag, hardware encoders only (NVENC, QSV, AMF, MF hardware), offered in the dialog only when the probe found one; MOV dropped (export design Decisions). Missing: manual check in `pnpm dev` | partial |
| F1.92 | AAC audio in the export | 0390: AAC-LC 384 kbps stereo from the shared `mix_block` at the project rate (speed, reverse, pitch, fades included), exact sample counts; A/V offset 0 in the WARP test. Missing: manual check in `pnpm dev` | partial |
| F1.93 | Export uses the same render graph as preview | 0390: `OfflineRenderer` (Exact) → the same `build_plan` + `Compositor` as the preview, then a BT.709 NV12 pass bit-exact with its CPU reference on WARP. Missing: manual check in `pnpm dev` | partial |
| F1.94 | Progress with ETA, cancel, background export while editing | 0390: dedicated below-normal export thread on the start snapshot (edits continue); progress card outside the preview with stage, percent, UI-computed ETA and Cancel (partial file removed); throttled while playing (0 / 1800 preview frames dropped during an export); quit asks to cancel a running export. Missing: manual check in `pnpm dev` | partial |
| F1.95 | Hardware-accelerated encoding with software fallback | 0390: session probe with real test encodes (NVENC, QSV, AMF, MF hardware/software; OpenH264 only when `CUTFRAME_ENCODERS` names it), fallback to the next candidate before the first packet, `CUTFRAME_ENCODERS` override; 4K30 HLG → 4K H.264 at 2.0× on NVENC, 1.6× on QSV. Missing: manual check in `pnpm dev` | partial |
| F1.96 | Export audio only (WAV, MP3, AAC) | 0400 backend: `ExportTarget::Audio` (16-bit PCM WAV, MP3 320 kbps CBR, AAC-LC 256 kbps in `.m4a` with faststart) from the shared `mix_block` at the project rate, the timeline to the sample, same job/check/report/cancel; tests decode each back (WAV and MP3 exact length, M4A within one AAC frame, 1 kHz tone at the clip volume). 0400 frontend: *Audio only* in the export dialog with WAV / MP3 / AAC (.m4a), the target's extension, summary `0:42 · MP3 · 320 kbps · about 1.7 MB`, busy beside a running video (Vitest: settings mapping and extensions, summary, dialog). Not manually tested in `pnpm dev`. | partial |
| F1.97 | Export the current frame as an image (PNG/JPG) | 0400 backend: `ExportTarget::Still` renders the frame at the playhead (`OfflineRenderer`, Rgba8, canvas size) and encodes PNG (RGB24) or JPEG (4:4:4, about quality 95) as a short pool job; the PNG of a golden scene matches its golden reference, the JPEG is 47.7 dB PSNR against the render. 0400 frontend: *Current frame* in the export dialog with PNG / JPEG at the playhead (its timecode shown, `time` sent), summary `Frame at 00:00:12:03 · 1920 × 1080 · PNG`, startable while a video or audio export runs and routed by job id without touching its card; the quit guard ignores it (Vitest: playhead time passed, concurrent routing, quit guard). Not manually tested in `pnpm dev`. | partial |
| F1.98 | Open the folder / play the file when the export finishes | 0400 backend: `revealExportedFile` / `openExportedFile`, accepted only for files this session's exports produced (`invalidEdit` otherwise; tested with an injected opener). 0400 frontend: *Show in folder* and *Play* (*Open* for an image) on the done toast and on the progress card's done state, failures as toasts (Vitest: buttons call the commands with `done.path`, every error kind worded). Not manually tested in `pnpm dev`. | partial |
| F1.99 | Clear error when export fails (disk full, encoder missing) | 0390: `ExportErrorKind` (mediaOffline, decodeFailed, noEncoder, encoderFailed, diskFull, writeFailed, gpu, internal) as one toast each with the media name or kept path; blocking issues listed before start; tests for disk full, offline media and encoder failure. Missing: manual check in `pnpm dev` | partial |

---

## Tier 2 — Essential creative tools

### Text

| ID | Feature | Notes | Status |
|---|---|---|---|
| F2.01 | Add a default text clip on a text track | 0510 (ADR-0009, `text.md`): `addClips` with a text source and `Placement::Overlay` (topmost free unlocked text track, else a new top track), label `addText`, 3 s; UI: `T`, Edit → Add text, timeline toolbar Text button, adds at the playhead and opens the docked editor. app-core command tests, Vitest (`addText.test.ts`). E2E (0490): `e2e/specs/05-text-title` passes on Windows (`pnpm e2e`) | done |
| F2.02 | Edit text in the inspector and inline in the preview | 0510: `setText` gesture (one history entry per editing session, Escape restores); docked `<textarea>` below the native preview (IME-safe; Enter = newline, Ctrl+Enter/blur commit), opened by double-click on the clip or preview layer or Enter; inspector Text field. app-core + shell tests, Vitest (`TextEditDock.test.tsx`, `textGesture.test.ts`). E2E (0490): `e2e/specs/05-text-title` passes on Windows (`pnpm e2e`) (docked editor) | done |
| F2.03 | Multi-line text, text box with auto-wrap | 0510: line breaks and wrap with a wrap width (fraction of canvas width) in cosmic-text layout, unhinted in canvas pixels so breaks match at any preview quality; inspector Paragraph section. Engine tests and goldens `text_styles`, `text_polish`. Not manually tested in `pnpm dev` | done |
| F2.04 | Font family from system fonts and bundled fonts | Bundled fonts must have permissive licences. 0510: bundled OFL fonts in `fonts/` (Noto Sans, Montserrat, Bebas Neue, Anton, Lobster; installer resource, licence list) plus system fonts via fontdb; `listFonts`; a missing family falls back to Noto Sans with a badge; inline font picker with search and groups. Engine tests, goldens, Vitest (`fonts.test.ts`). Not manually tested in `pnpm dev` | done |
| F2.05 | Import custom font files | 0510: `importFonts` / `importFontsDialog` copy fonts into app data (deduplicated by hash, non-fonts rejected with a reason); Import font… in the picker applies the first family. Engine test `imports_are_copied_deduplicated_and_rejected_when_not_fonts`, Vitest. Projects store the family name only (a project moved to another PC shows the missing-font badge). Not manually tested in `pnpm dev` | done |
| F2.06 | Size, colour, bold, italic, underline, case | 0510: `setTextStyle` (multi-clip, gestures for sliders): size (fraction of canvas height), colour + alpha, weight (synthetic bold when the face is missing), italic (synthetic slant), underline, case (as typed / upper / lower / title). Tests in `app-core` (case byte map proptest), goldens `text_polish`, `text_styles`, Vitest (`TextInspector.test.tsx`). UI offers weights 400/700 only. E2E (0490): `e2e/specs/05-text-title` passes on Windows (`pnpm e2e`) (size, colour, bold) | done |
| F2.07 | Alignment, letter spacing, line spacing | 0510: left / centre / right, letter spacing (em), line spacing (×). Engine test `alignment_moves_short_lines`, golden `text_styles`, Vitest. Not manually tested in `pnpm dev` | done |
| F2.08 | Stroke / outline (colour, width) | 0510: CPU raster stroke with round joins (tiny-skia), toggle keeps values. Golden `text_polish`, Vitest. Not manually tested in `pnpm dev` | done |
| F2.09 | Shadow (colour, opacity, blur, distance, angle) | 0510: blurred silhouette (own 3-pass box blur) with offset by distance and angle; includes emoji. Golden `text_emoji`, engine test that effects never move the text, Vitest. Raster + shadow + glow measured 50 ms in the debug build (budget 8 ms, release not measured; cached for static titles). Not manually tested in `pnpm dev` | done |
| F2.10 | Background box (colour, opacity, padding, corner radius) | 0510: rounded rectangle behind the text block. Golden `text_styles`, Vitest. Not manually tested in `pnpm dev` | done |
| F2.11 | Glow | 0510: blurred silhouette in the glow colour and radius. Golden `text_styles`, Vitest. Not manually tested in `pnpm dev` | done |
| F2.12 | Gradient fill | 0510: linear gradient fill (colour → colour, angle). Golden `text_styles`, preview-vs-export parity scene, Vitest. Not manually tested in `pnpm dev` | done |
| F2.13 | Emoji and full Unicode (RTL, CJK, Polish diacritics) | Text shaping. 0510: cosmic-text (HarfRust shaping, bidi, per-script fallback to Windows fonts), colour emoji from system Segoe UI Emoji (COLR; checked on Windows 11 only). Goldens `text_polish`, `text_emoji`, `text_cjk`, `text_rtl` (OFL subset fixtures), bidi and colour-emoji tests, preview and export draw identical pixels. Not manually tested in `pnpm dev`; Windows 10 emoji not checked | done |
| F2.14 | Per-character / per-word styling (rich text) | 0590: `ClipSource::Text.spans` (byte ranges of the typed content: colour, weight, italic, underline, size; schema v14), `SetTextSpanStyle` with undo, spans remapped on text edits and kept by caption split/merge; docked editor toolbar B / I / U, colour, A− / A+, Clear and Ctrl+B / I / U. app-core span and command tests, golden `text_rich_spans`, Vitest `richText.test.ts`, `TextEditDock.test.tsx`, e2e `14-text-advanced.spec.ts`. Not manually tested in `pnpm dev` | done |
| F2.15 | Curved / arc text | 0590: `TextStyle.curve` −1…1 (concentric arcs after wrapping, the layer box grows to the bent ink), inspector Paragraph → Curve slider with reset. Goldens `text_curve_arch`, `text_curve_multiline`, engine layout tests, Vitest `TextInspector.test.tsx`, e2e `14-text-advanced.spec.ts`. Not manually tested in `pnpm dev` | done |
| F2.16 | Text style presets (one-click styles) | 0590: 15 bundled styles (8 at first, 7 more later: comic, soft glow, ocean, fire, elegant, sticker, retro) (`ui/src/features/text/presets.ts`, bundled fonts only) in the Library's Text tab → Styles; a click applies `setTextStyle` `preset` (everything but the karaoke highlight) to the selected titles in one undo step, or adds a styled title at the playhead. Vitest `presets.test.ts`, `TextLibrary.test.tsx`, e2e `14-text-advanced.spec.ts`. Tiles are a CSS approximation. Not manually tested in `pnpm dev` | done |
| F2.17 | Save own text style preset | 0590: inspector Text → Save style… stores the title's style in app-data `presets.json` (`textPresets`, list/save/delete over IPC, not undoable); Library Text → My styles applies or deletes (with a confirm). `presets.rs` tests (round trip across instances, invalid styles dropped), Vitest `SaveTextStyleDialog.test.tsx`, `TextLibrary.test.tsx`, e2e `14-text-advanced.spec.ts`. Not manually tested in `pnpm dev` | done |
| F2.18 | Text animations: in, out, loop, with duration | 0580: titles and captions have `visual`, so `Clip.animations` (in / out / combo with durations) evaluate in `text_layer` like any clip; inspector Animation section and Library clicks apply to them. Evidence: plan test `text_clips_take_in_out_and_combo_animations` (0590), e2e `14-text-advanced.spec.ts` (templates with in/out and combo). Not manually tested in `pnpm dev` | done |
| F2.19 | Text templates (styled, animated title compositions) | 0590: 13 self-authored templates (6 at first, 7 more later: chapter, Shorts hook, quote, end card, location, reaction, breaking news) (style + localised default text + in/out/combo animations + position) in the Library's Text tab → Templates; `addTextTemplate` adds one at the playhead as one *Add text* undo step and opens the docked editor. Single-layer only (no multi-layer compositions). Vitest `presets.test.ts` (animation ids exist with the right slot), `TextLibrary.test.tsx`, e2e `14-text-advanced.spec.ts`. Not manually tested in `pnpm dev` | done |
| F2.20 | Typewriter / per-character reveal animations | 0590: reveal animation packages `typewriter`, `typewriter-out`, `word-by-word`, `letters-fade-in` (`animation.reveal`, category Text, `textOnly`: offered for titles and captions only), evaluated in the render plan and drawn by the text raster (preview = export). Plan test `typewriter_reveal_in_the_plan`, goldens `text_typewriter_mid`, `text_letters_fade_mid`, Vitest `AnimationSection.test.tsx`, `TextLibrary.test.tsx`, e2e `14-text-advanced.spec.ts`. Not manually tested in `pnpm dev` | done |

### Transitions

| ID | Feature | Notes | Status |
|---|---|---|---|
| F2.21 | Add a transition on the cut between two adjacent clips (drag from library or click on cut) | `Clip.transition` on the left clip (schema v11), `SetTransition` with undo; library tile drag onto a highlighted cut (pointer drag), click a cut then a tile or pick in the inspector grid; Delete removes. app-core command tests, Vitest `transitions.test.ts`, `LibraryPanel.test.tsx`, e2e `10-transitions.spec.ts`. Manual check in `pnpm dev` pending | done |
| F2.22 | Basic set: cross dissolve, fade to black/white, wipe, slide, push, zoom, blur, spin | 9 `transition` packages (`cross-dissolve`, `fade-black`, `fade-white`, `wipe`, `slide`, `push`, `zoom`, `blur`, `spin`), golden frame per package (`golden_effects/transitions.rs`), preview/export parity (`wipe`) | done |
| F2.23 | Stylised set: glitch, flash, light leak, page curl, ink, shape reveals | 6 packages (`glitch`, `flash`, `light-leak`, `page-curl`, `ink`, `shape-reveal` with circle/diamond/star/heart), golden frames; page curl is a 2D approximation | done |
| F2.23a | More transitions for quick YouTube cuts: whip pan, pixelize, blinds, barn door, clock wipe, mosaic, swirl, ripple | 8 single-pass packages (`whip-pan`, `pixelize`, `blinds`, `barn-door`, `clock-wipe`, `mosaic`, `swirl`, `ripple`) with preview strips, a golden frame each and goldens for their parameters (`golden_effects/transitions.rs`). Not manually tested in `pnpm dev` | done |
| F2.24 | Adjustable duration (handles/overlap uses media beyond the cut) | Window centred on the cut, handles via `Clip::handle_sample_time`; where media runs out the edge frame is held for the full duration (hatched band on the timeline). Edge drag and inspector field (`SetTransitionDuration` gesture), clamps and `normalize_transitions` after every track edit; goldens at progress 0.25/0.5/0.75 with and without handles; 4K playback scenario `CUTFRAME_PLAYBACK=transitions` | done |
| F2.25 | Apply transition to all cuts | Inspector "Apply to all cuts": one `setTransition` with package, duration and params on every cut of the track, one undo step (app-core test, Vitest) | done |
| F2.26 | Animated preview thumbnails in the transitions library | 8-frame `preview.png` strips for all 15 transitions from the `effect_previews` generator, animated on hover in the library and inspector grid | done |
| F2.27 | Transition parameters (direction, softness, colour) | Manifest params (choice/float/color) per package, inspector widgets from `ParamInfo`, `SetTransitionParam` gesture; Vitest `params.test.ts`, `TransitionInspector.test.tsx` | done |

### Filters and adjustments

| ID | Feature | Notes | Status |
|---|---|---|---|
| F2.28 | Filter library (look presets) with intensity slider | 12 `filter` packages (`effects/<id>/`, e.g. `warm-film`, `teal-orange`, `mono-noir`) with preview strips; intensity = instance `mix`, keyframable. Inspector Filter section (`FilterSection.tsx`), library click/drag. Golden frame per filter (`tests/golden/effects/filter-*.png`), mix 0.5 and disabled scenes; Vitest `looks.test.ts`, `LookInspector.test.tsx`. Manual check in `pnpm dev` pending | done |
| F2.29 | Basic adjustments: brightness, contrast, saturation, exposure, temperature, tint | `adjust` package (one per clip), sliders with keyframes in the Adjust section; `SetEffectParam` gesture. Golden frame per parameter (`adjust-*.png`) plus default-identity check | done |
| F2.30 | More adjustments: highlights, shadows, whites, blacks, vibrance, fade | Same `adjust` package; golden frame per parameter | done |
| F2.31 | Detail: sharpen, clarity, vignette, grain | Same `adjust` package; clarity as two quarter-scale blur passes, grain from `fx_hash` (deterministic); golden frame per parameter | done |
| F2.32 | Auto adjust (one-click auto exposure/colour) | `auto_adjust`: renders the clip alone at 256 px (`engine::render::sample`), `app_core::adjust::auto` sets temperature, tint, exposure, blacks, whites; one `autoAdjust` undo step. Media and freeze clips only | done |
| F2.33 | Apply filter/adjustment to all clips | `apply_effect_to_all`: copies the filter or adjust instance (static values at the playhead, mix, LUT) to every other clip on unlocked video tracks; one undo step. Keyframes are not copied | done |
| F2.34 | Filter or adjustment as its own segment on a track (adjustment layer affecting everything below for its duration) | `TrackKind::Adjustment` + `ClipSource::Adjustment` (schema 10); runs its stack over the canvas composited so far. `add_adjustment_clip`, library drop on empty track space, "Add adjustment layer" action. Golden `adjustment-layer.png` checks it affects only tracks below | done |
| F2.35 | Save own adjustment preset | `presets.json` in app data (`src-tauri/src/presets.rs`): save/list/delete/apply adjust presets; preset list in the Adjust section. Not undoable (app data, not project) | done |
| F2.36 | Import LUT (`.cube`) | `app_core::lut::parse_cube` (3D, size 2..=65); LUTs referenced by path in `Project.luts` like media, relinkable (`relink_lut`), missing LUT renders as identity with a badge and an export notice; 3D texture in the `adjust` pass with `lutAmount`. Goldens `adjust-lut*.png` | done |
| F2.37 | Before/after comparison in the preview | `set_preview_compare`: preview-only split (left without filters/adjust/effects/adjustment clips, right full), `\` shortcut and transport button; never in export. Pixel-exact test against offline renders | done |

### Video effects

| ID | Feature | Notes | Status |
|---|---|---|---|
| F2.38 | Effects library: blur, shake, zoom pulse, glitch, VHS, RGB split, mirror, kaleidoscope, film grain, light leaks, sparkle, retro, etc. | 0570: 19 listed `effect` packages, data only (`effects/<id>/effect.json` + `shader.wgsl` + `preview.png`): `gaussian-blur`, `motion-blur`, `shake`, `zoom-pulse`, `digital-glitch`, `rgb-split`, `vhs`, `old-film`, `film-grain`, `mirror`, `kaleidoscope`, `fisheye`, `pixelate`, `light-leaks`, `sparkle`, `glow`, `privacy-blur`, `border`, `film-frame`; library Effects tab with categories, click applies to the selection. Goldens per package found from the catalogue (`golden_effects/video_effects.rs`, `tests/golden/video-effects/`), time-driven effects change between frames. Not manually tested in `pnpm dev` | done |
| F2.39 | Effect parameters in the inspector | 0570: Effects section (`EffectsSection.tsx`): intensity and every manifest parameter with a widget by type (sliders, check box, select, colour, point as X/Y), keyframe diamonds on animatable ones, reset; `setEffectParam` gestures. Vitest `EffectsInspector.test.tsx`, `effectStack.test.ts`; e2e `12-effects.spec.ts`. Not manually tested in `pnpm dev` | done |
| F2.40 | Effect applied to a clip vs. effect segment on its own track | 0570: an effect tile dropped on a clip appends it to the stack; dropped on empty track space it becomes an effect segment (adjustment clip holding the effect, `addAdjustmentClip`) that affects every track below for its range. Golden `effect-segment-mirror`, Vitest `LibraryPanel.test.tsx`. Not manually tested in `pnpm dev` | done |
| F2.41 | Stack multiple effects; reorder; enable/disable | 0570: `MoveEffect` command and `moveEffect` IPC (one undo step), the same effect may stack twice; inspector rows with up/down, eye toggle and remove. app-core tests `move_effect_reorders_one_stack`, `the_same_effect_stacks_twice_unless_it_replaces_itself`; golden `stack-pixelate-kaleidoscope` (order matters, a disabled effect is skipped); e2e `12-effects.spec.ts`. Reorder is by buttons, not by drag | done |
| F2.42 | Mosaic / pixelate / blur region (privacy blur) | 0570: `privacy-blur` package: blur or mosaic inside an ellipse or rectangle (or outside with `invert`), keyframable centre, size, strength, feather; plus `pixelate` for the whole picture. Goldens `privacy-blur*`, `privacy-mosaic` check the outside is untouched. "Blur faces" (F3.39, 0765) keys the region automatically to follow each face. Missing: no on-preview handle to drag the region (set by sliders or keyframes) | partial |
| F2.43 | Frames and borders | 0570: `border` (colour, width, rounded corners, picture shrinks inside) and `film-frame` (film strip with sprocket holes) packages; goldens `border`, `film-frame`; e2e `12-effects.spec.ts` reads the white border in the preview. Not manually tested in `pnpm dev` | done |

### Library UX (shared by text, transitions, filters, effects, stickers)

| ID | Feature | Notes | Status |
|---|---|---|---|
| F2.44 | Categories and animated previews | 0530: Library tab next to Media and Captions; a tab per package kind present (design §9.1 kinds) and category chips from the manifest `category` in the design's order, an unknown key from a newer package shown as-is; a tile shows `preview.png` as an 8-frame strip stepped by `background-position` on hover only, else a placeholder and the name. Vitest: `features/library/effects.test.ts`, `LibraryPanel.test.tsx`. Missing: no package ships a preview strip yet (the `engine --test effect_previews -- --ignored` generator and the committed strips arrive with 0540/0570), and effects cannot be applied yet (0540). Not manually tested in `pnpm dev` | partial |
| F2.45 | Search | 0530: search over the localized package name and its tags, English fallback per locale, every whitespace-separated term must match; clears with Esc or the clear button. Vitest: `features/library/effects.test.ts` (case, Polish text, tag-only match, multi-term, no match), `LibraryPanel.test.tsx`. Not manually tested in `pnpm dev` | done |
| F2.46 | Favourites | 0530: star on each tile, `favoriteEffects` in `preferences.json` (v3, v2 → v3 migration and `preferences-v3.json` fixture; an uninstalled id is kept), favourites-only filter. Rust tests: `preferences.rs`; Vitest: `LibraryPanel.test.tsx`, `effects.test.ts`. Not manually tested in `pnpm dev` | done |
| F2.47 | Drag from library to timeline / clip | 0530: a tile is a drag source with a typed payload (`application/x-cutframe-library`, `{ kind, effectId }`) and `readLibraryDrag` for future targets. 0580: an animation tile also applies on click to the selected clips. Vitest: `features/library/effects.test.ts`, `LibraryPanel.test.tsx`. Missing: no drop target for filters, effects and transitions (`add_effect`, `set_transition`) — arrives with 0540/0550. Not manually tested in `pnpm dev` | partial |

### Clip animations

| ID | Feature | Notes | Status |
|---|---|---|---|
| F2.48 | Clip in animations (fade, zoom, slide, spin, bounce, blur in) | 0580: `Clip.animations.in` holds an animation package (`fade-in`, `zoom-in`, `slide-in-left`/`right`, `spin-in`, `bounce-in`) whose motion curves modify opacity, scale, position and rotation per frame in the shared render plan (preview and export); package data in `effects/*/effect.json`, IPC `set_clip_animation`, inspector Animation section and one-click library apply. Rust tests: `effects.rs` (`motion_curves_*`, `in_runs_*`), plan test `clip_animations_modify_the_plan_only_with_the_catalog`; goldens `animation_fade_in_mid`, `animation_zoom_in_mid`; Vitest `clipAnimation.test.ts`, `AnimationSection.test.tsx`. Missing: blur in needs the package shader pass from 0570. Not manually tested in `pnpm dev` | partial |
| F2.49 | Clip out animations | 0580: `Clip.animations.out` with `fade-out`, `zoom-out`, `slide-out-left`/`right`, `spin-out`, authored rest to gone; a short clip scales the in and out windows proportionally (`D / (d_in + d_out)`, a lone window longer than the clip also scales). Rust tests: `effects.rs` (`out_runs_at_the_end_and_reaches_gone`, `a_lone_in_window_longer_than_the_clip_scales_to_fit`, `in_runs_at_the_start_out_at_the_end_and_short_clips_scale_both`); Vitest `clipAnimation.test.ts` (`animationWindowsScaled`). Not manually tested in `pnpm dev` | done |
| F2.50 | Combo / loop animations | 0580: `Clip.animations.combo` with the non-looping `ken-burns` and the looping `pulse`; a loop repeats every stored duration, a non-looping combo runs for the whole clip. Setting a combo replaces in/out (and either of them replaces a combo) in one undo step; `set_clip_animation` validates the kind and slot. Rust tests: `effects.rs` (`a_looping_combo_repeats_every_duration`, `a_missing_package_or_slot_leaves_the_clip_alone`), command tests in `command/animation.rs` (`setting_a_combo_clears_in_and_out_and_vice_versa`); Vitest `clipAnimation.test.ts`, `AnimationSection.test.tsx`. Not manually tested in `pnpm dev` | done |
| F2.51 | Animation duration | 0580: each slot stores `duration` in flicks; `set_clip_animation` with `null` uses the package's `defaultDurationMs`, both are rounded to the nearest project frame (at least one); `set_clip_animation_duration` edits a set slot (one undo step, a gesture while dragging). Inspector shows the duration for in/out and a looping combo, and explains the scaling of in + out on a short clip. Rust tests: `command/animation.rs`; Vitest `clipAnimation.test.ts` (`animationDuration*`), `AnimationSection.test.tsx`. Not manually tested in `pnpm dev` | done |
| F2.52 | Ken Burns pan-and-zoom for images | 0580: `ken-burns` combo package (slow 1.02 → 1.12 scale with a small pan, `easeInOut`) applied to a photo's clip as a whole-clip combo, from the inspector's Combo slot or by clicking the library tile. Same render path as every clip animation (plan and goldens above). Not manually tested in `pnpm dev` | done |

### Keyframes

| ID | Feature | Notes | Status |
|---|---|---|---|
| F2.53 | Keyframes on transform and opacity | Model: animated properties. Backend (0520): `Animated::at` with `Interpolate` (f32, Vec2, crop, colour) and easing; the render plan evaluates transform and opacity per frame in preview and export (plan test, golden `keyframed_position_and_opacity_animate_per_frame`, parity scene); `setClipProperty` with `at` sets or creates a keyframe; text clips animate too. UI (0520): diamond toggle next to position, scale, rotation, opacity and crop; edits on an animated property set the keyframe at the playhead; inspector values from `evaluateClip` (Vitest `KeyframeInspector.test.tsx`); not manually tested in `pnpm dev` | done |
| F2.54 | Keyframes on volume | Backend (0520): keyframed volume in the mixer, piecewise-linear gain without allocation (tests `keyframed_volume_ramps_are_sample_exact`, `eased_volume_under_a_fade_follows_the_curve_within_a_tenth_of_a_db`). UI (0520): volume diamond toggle in the Audio section, value from `evaluateClip`; 0610: points on the timeline volume line (F2.80). Not manually tested in `pnpm dev` | partial |
| F2.55 | Keyframes on filter intensity, adjustments and effect parameters | Backend (0520): generic mechanism only (`Interpolate`, animated visitor, `AnimTarget` tagged by kind), so filter and effect parameters need no model change when tasks 0540/0570 add them. Missing: filters/effects on clips and their UI | partial |
| F2.56 | Keyframes on mask and crop | Backend (0520): crop insets interpolate (`CropInsets: Interpolate`) and are evaluated per frame; masks get the same mechanism in task 0560. UI (0520): crop diamond toggle. Missing: masks (task 0560) | partial |
| F2.57 | Add/remove keyframe at playhead; previous/next keyframe navigation | Backend (0520): `toggleKeyframe`, `removeKeyframes`, `clearAnimation` (undoable, command tests). UI (0520): Keyframes inspector section with previous, add/remove at playhead and next; shortcuts Alt+K, Alt+[ and Alt+] (Edit menu; tests in `keyframes.test.ts`, `shortcuts.test.ts`); not manually tested in `pnpm dev` | done |
| F2.58 | Keyframe markers on the clip in the timeline; drag to retime | Backend (0520): `moveKeyframes` gesture (frame snap, per-clip clamp, collision error), boundary keyframes on trim and split, keyframe times scaled on speed change (tests, proptests). UI (0520): diamonds on selected clips, click/Ctrl/Shift selection, drag as one `moveKeyframes` gesture with frame rounding, per-clip clamp and snapping, Delete removes (`keyframeMarks.test.ts`); not manually tested in `pnpm dev` | done |
| F2.59 | Easing: linear, ease in, ease out, ease in-out, hold | Backend (0520): named curves at CSS reference values (within 1e-6) and hold; `setKeyframeEasing`. UI (0520): preset buttons in the Keyframes section and in the diamond context menu (`easing.test.ts`); not manually tested in `pnpm dev` | done |
| F2.60 | Custom Bézier easing / graph editor | Backend (0520): `Easing::Bezier { x1, y1, x2, y2 }` with validation and exact split (schema 8). UI (0520): Bézier graph editor with two draggable handles (x clamped to [0,1], arrow keys), sent on release (`easing.test.ts`, `KeyframeInspector.test.tsx`); not manually tested in `pnpm dev` | done |
| F2.61 | Motion path shown in the preview | Backend (0520): `PreviewLayout.motionPath` with the position keyframes; the native overlay draws the path and discs (overlay test). UI (0520): keyframes can now be made in the UI; the path shows for the single selected clip with two or more position keyframes; not manually tested in `pnpm dev` | done |

### Compositing

| ID | Feature | Notes | Status |
|---|---|---|---|
| F2.62 | Picture-in-picture overlays on overlay tracks | Overlay tracks with position, scale, rotation, crop and opacity per clip (F1.70-F1.75), drawn above the main track (`overlays_draw_above_main_and_hidden_tracks_not_at_all` golden); audited in 0560, nothing missing | done |
| F2.63 | Blend modes: normal, darken, multiply, colour burn, lighten, screen, colour dodge, add, overlay, soft light, hard light, difference, exclusion | Backend (0560): `VisualProps.blend` (13 modes, schema v12), blend pass after each non-normal layer on the R'G'B' canvas (`shaders/blend.wgsl`), goldens per mode and a flat-colour formula test (`golden/compositing/blend-*`). UI (0560): Blend mode select in Transform with reset (`CompositingInspector.test.tsx`); not manually tested in `pnpm dev` | done |
| F2.64 | Masks: linear, mirror (band), circle, rectangle with rounded corners, heart, star | Backend (0560): hidden single-instance package `effects/mask` (SDF per shape: linear, mirror, circle, rounded rectangle, heart, star), goldens per shape. UI (0560): Mask section with shape tiles and None (`CompositingInspector.test.tsx`); not manually tested in `pnpm dev` | done |
| F2.65 | Mask position, size, rotation, feather, invert | Backend (0560): centre, width, height, rotation, roundness, feather and invert parameters (keyframable), goldens for feather, invert and a moved rotated rectangle; `PreviewLayout.mask` with engine-drawn outline and handles. UI (0560): sliders with keyframe diamonds, Invert, preview handle drags for centre, width, height and rotation (`mask.test.ts`, `pointer.test.ts`); not manually tested in `pnpm dev` | done |
| F2.66 | Chroma key (colour picker, intensity, edge/shadow, spill) | Backend (0560): hidden package `effects/chroma-key` (CbCr distance, intensity, edge softness, spill removal), first in the stack; `pickPreviewColor` renders the clip alone and reads a pixel; goldens. UI (0560): Chroma key section with on/off, colour field, preview eyedropper (Esc cancels) and sliders (`CompositingInspector.test.tsx`, `pointer.test.ts`); not manually tested in `pnpm dev` | done |
| F2.67 | Images with transparency (PNG, WebP) composite correctly | PNG/WebP straight alpha is premultiplied on upload and composited over (`image_alpha_over_colour` golden); audited in 0560, nothing missing | done |
| F2.68 | Video with alpha channel (ProRes 4444, VP9 alpha WebM) | Backend (0560): alpha pixel formats decode as straight-alpha full-range RGB, VP8/VP9 with `alpha_mode=1` decode through libvpx, never in hardware; ProRes 4444 and VP9 alpha fixtures with goldens and seek tests. Partial on macOS: its FFmpeg build has no libvpx, so VP9 alpha shows opaque there (ProRes 4444 works) | partial |
| F2.69 | Split-screen layout presets | Backend (0560): `applySplitLayout` (side by side, top/bottom, three columns, one+two, 2x2 grid; bottom track first, centre crop to the cell, one undo step; app-core tests). UI (0560): layouts in the clip context menu for 2-4 selected clips (`menus.test.ts`); not manually tested in `pnpm dev` | done |
| F2.70 | Canvas aspect ratio presets: 16:9, 9:16, 1:1, 4:3, 3:4, 4:5, 21:9, 2.35:1, custom | UI (0560): project settings presets 16:9, 4K, 9:16, 1:1, 4:3, 3:4, 4:5, 21:9, 2.35:1 and custom (`settings.ts`); canvas sizes were already free-form | done |
| F2.71 | Preview guides: safe areas, rule-of-thirds grid, centre lines, social-app UI overlay | Backend (0560): `PreviewOverlay.canvasGuides` drawn by the engine over the preview (also while playing, never exported). UI (0560): Guides menu in the preview bar (safe areas, thirds, centre lines, short-video app UI), remembered in `localStorage`; not manually tested in `pnpm dev` | done |

### Stickers and overlays

| ID | Feature | Notes | Status |
|---|---|---|---|
| F2.72 | Sticker library (static and animated) | Out of scope (private hobby use): licensed content is a public-product need; use own files. Was: Content | n/a |
| F2.73 | Import own stickers (PNG, GIF, APNG, animated WebP) | Done (task 0600, design `docs/design/stickers-shapes.md`): animated GIF/APNG probe as video with `info.animated` and clips carry `source.loop_len`, so they repeat seamlessly at any project frame rate (golden `sticker_alpha`/`sticker_loop`); animated WebP is decoded by `image-webp` (ADR-0012) and `.apng` is in `MEDIA_EXTENSIONS`; *Add sticker…* in the media bin's `+` menu, its context menu and *File* imports through the normal job and places the clips at the playhead (`Placement::Overlay`); the media item shows an *Animated* badge; alpha is straight, so no black fringe. Verified by `e2e/specs/13-stickers-shapes.spec.ts` (sticker loop, stretch, save/reload) | done |
| F2.74 | Sticker in/out/loop animations | Done (tasks 0580, 0600): a sticker is an image or video clip, so `Clip.animations` (F2.48-F2.52) applies unchanged, including the looping `pulse` combo; a sticker's in/out is the same fade/zoom/slide/spin/bounce. Animated stickers also repeat via `source.loop_len` (F2.73), so a long sticker clip loops its frames while a callout animation runs on top. Only F2.48's blur-in gap remains (a shader package, not sticker-specific) | done |
| F2.75 | Shapes (rectangle, circle, arrow, line) with fill/stroke | Done (task 0600, design `docs/design/stickers-shapes.md`): `ClipSource::Shape { style }` on video tracks (`shape.rs`: kinds, defaults, ranges, `check`), rastered with `tiny-skia` into the shared text raster cache (`RasterKind::Shape`); timeline *Shape ▾*, Edit → Add shape and `add_clips`/`set_shape_style`; inspector *Shape* section (kind label, width/height % of canvas width, rectangle corner radius, fill and stroke with colour + alpha, the last paint cannot be switched off); transform, keyframes and 0580 animations work, crop/fit hidden; schema v13; goldens `shape_rect`/`ellipse`/`arrow`/`line_rotated`/`alpha_overlay`. Verified by `e2e/specs/13-stickers-shapes.spec.ts` (all kinds, stroke, undo/redo, export) | done |

### Audio basics

| ID | Feature | Notes | Status |
|---|---|---|---|
| F2.76 | Background music on audio tracks | Audited in 0610: audio files import onto the first unlocked audio track (`Placement::Append`) and mix, play and export with clip volume, fades, pan and track volume | done |
| F2.77 | Extract audio from a video file into the media panel | 0610 (design `audio-basics.md`): media bin context menu Extract audio, `extract_audio` job decodes with the playback `AudioReader` into 16-bit stereo WAV (`hound`) in `<project folder>/<stem> audio/` or `<Music>/Cutframe/`, added as media in one undo step. Tests: extract equals reader output, cancel deletes the file, Vitest. Not manually tested in `pnpm dev` | partial |
| F2.78 | Voiceover recording from a microphone (device picker, level meter, countdown) | 0610: Voiceover panel (Edit menu, timeline toolbar): device and channel pickers, input meter, 3-2-1 countdown, records while the timeline plays; cpal input callback without allocation into a lock-free ring, writer thread (mono f32 WAV), take placed by `place_take` from the clock (latency correction preference) on a new "Voiceover N" track in one undo step; macOS `NSMicrophoneUsageDescription`. Tests: `place_take` table, allocation test of the input callback, synthetic-input recorder tests, e2e `19-voiceover.spec.ts`. 0611: recording with the timeline paused (take at the playhead, preference `recordingPlayTimeline`), long-take drift correction (clock fit `LineFit`, resampled with `swr_set_compensation`, stage "Aligning the voiceover"). Tests: drift fits and resampling, 500 ppm take, Vitest. Missing: manual test with a real microphone | partial |
| F2.79 | Fade handles directly on timeline clips | 0610: fade-in/out handles at the top of clips with sound, drawn ramps, frame-snapped `setClipProperty(fadeIn/fadeOut)` gesture with a readout. Vitest `fadeHandles.test.ts`. Not manually tested in `pnpm dev` | partial |
| F2.80 | Volume line on the clip (rubber band) with keyframes | 0610: the volume line draws the keyframed curve (all easings); Ctrl/Cmd+click toggles a point, right-click Delete point, dragging a point moves time and value in one `setVolumeKeyframe` gesture. app-core tests and proptests, Vitest. Not manually tested in `pnpm dev` | partial |
| F2.81 | Track volume and master volume | 0610: `Track.volume`, `Project.masterVolume` (0..=4, schema 16), `setTrackVolume` / `setMasterVolume` gestures (track volume works on locked tracks), applied in the shared `mix_block` (preview and export); track header and master strip popovers. Tests in app-core, mixer and Vitest. Not manually tested in `pnpm dev` | partial |
| F2.82 | Audio level meters (master, per track) | 0610: `mix_block` fills `MixLevels`, the feeder pushes level frames into a ring and the tick reporter sends the audible ones as `audio-levels` (at most 30 Hz, zeros on stop; the output callback is unchanged); master stereo meter with peak hold and clip light, per-track bars. Tests: level ring, throttle, Vitest meter maths. 0611: limiter gain-reduction bar on the master meter and a live LUFS readout (momentary, short-term, integrated, true peak). Not manually tested in `pnpm dev` | partial |
| F2.83 | Pan / balance; mono/stereo handling | 0610: `AudioProps.pan` (-1..=1, equal-power law with unity at the centre), inspector Pan slider; mono sources play on both channels, multichannel is downmixed to stereo (audited). Tests: `pan_gains` table and proptest, mixer tests. 0611: per-clip channel mode `AudioProps.channels` (stereo, left only, right only, mono, swap; schema 17), inspector Channels select. Not manually tested in `pnpm dev` | partial |
| F2.84 | Audio speed change with pitch options | Covered by 0370 (F1.79 constant speed, F1.80 preserve-pitch toggle with `atempo` or `asetrate`); audited in 0610. Pitch shift without a speed change stays out of scope | done |
| F2.85 | Manual beat markers on music clips | 0610: **B** adds a clip marker (beat colour) to the audio clip under the playhead, one undo step per tap, also while playing; clip markers are snap targets for moves and trims. Vitest `beatMarker.test.ts`, `editDrag.test.ts`. Not manually tested in `pnpm dev` | partial |
| F2.86 | Built-in sound effects library | Out of scope (private hobby use): licensed content is a public-product need; use own files. Was: Content | n/a |
| F2.87 | Built-in royalty-free music library | Out of scope (private hobby use): licensed content is a public-product need; use own files or the YouTube Audio Library. Was: Content | n/a |

### Timeline productivity

| ID | Feature | Notes | Status |
|---|---|---|---|
| F2.88 | Timeline markers (add, colour, label, jump, list) | `Project.markers` + `AddMarker`/`RemoveMarker`/`UpdateMarker` (undoable, sorted, validated; `command/markers.rs`); flags drawn on the ruler, project markers join snap targets; `M` adds at the playhead; `MarkersPanel` lists, jumps (previous/next), edits labels inline, cycles the palette, deletes; View → Markers panel. Vitest: `features/timeline/markers.test.ts`, `drop.test.ts`, `editDrag.test.ts`; Rust: `command/markers/tests.rs`. Manual check in `pnpm dev` on Windows pending | done |
| F2.89 | Clip markers | `Clip.markers` as offsets from the clip start, carried through trims/splits and dropped outside the new range (`timeline.rs`); `MarkersPanel` adds/edits/deletes them for the clip under the playhead or the selected clip; drawn on the clip body. Rust: `command/markers/tests.rs`; Vitest: `features/timeline/markers.test.ts`. Manual check in `pnpm dev` on Windows pending | done |
| F2.90 | Compound clip: combine selected clips into one; open/edit; uncombine | 0640 (`compound-group-speed-curves.md`): the timeline is embedded in the clip (depth 4, copies are independent). `combineClips` (Alt+G), `uncombineClip` (Alt+Shift+G), `openCompound` (double-click, breadcrumb back); every edit works inside, the outer clip follows the inner length; effects, transitions, speed, curves and sound on the whole. Refused on a compound: freeze frame, detach audio, replace media, tracking, uncombining while retimed. Rust `command/compound/tests.rs`, `sequence_tests`, goldens `compounds/`, `audio_compound.rs`, `src-tauri/src/compound_tests.rs`; Vitest `compounds.test.tsx`; e2e `20-groups-compounds-curves`. Not checked by ear or on real phone footage | done |
| F2.91 | Group clips (move together without nesting) | 0640: `Clip.group`, `groupClips` (Ctrl+G) and `ungroupClips` (Ctrl+Shift+G); a group selects, moves, deletes, copies and combines together, trims and splits stay per clip; badge on the clip. Rust `command/linking/group_tests.rs`; Vitest `selection`, `linking`, `editDrag` tests; e2e `20-groups-compounds-curves` | done |
| F2.92 | Rename clips; clip colour labels | `RenameClip` and `SetClipColor` commands (undoable); the Inspector's Clip section edits the name (context menu Rename clip focuses it) and picks from `CLIP_COLORS` or clears the colour; the clip body is drawn in that colour. Rust: `command/markers/tests.rs`; Vitest: `features/inspector/sections.test.ts`, `features/timeline/menus.test.ts`. Manual check in `pnpm dev` on Windows pending | done |
| F2.93 | Track height and thumbnail size | `uiStore.trackHeight` and `thumbnailSize`, persisted in `localStorage`; View options menu sliders; the canvas scales lanes, bodies, gaps and thumbnails from them. Vitest: `features/timeline/geometry.test.ts`, `hitTest`/`drop` tests. Manual check in `pnpm dev` on Windows pending | done |
| F2.94 | Set clip duration numerically | Inspector Clip length field parses `hh:mm:ss:ff`, `mm:ss:ff`, `ss:ff` or seconds (`parseDuration`) and calls `setClipDuration` (end-edge `TrimClip`, clamped, no ripple, `SetClipDuration` history label); stills keep the Duration section. Vitest: `lib/time.test.ts`. Manual check in `pnpm dev` on Windows pending | done |
| F2.95 | Speed curves: presets (montage, hero, bullet, jump cut, flash in/out) and custom curve | 0640: `setSpeedCurve`, six presets and a point editor (2 to 16 points, 0.1x to 10x) in the inspector; source time is an exact integer integral, the same in preview and export; own sound stage (`audio/curve.rs`) with or without preserved pitch, silent above 4x. No frame blending in slow parts (0780). Rust property tests, `audio_pace.rs`, goldens; Vitest `speedCurve.test.ts`, `SpeedCurveEditor.test.tsx`; e2e `20-groups-compounds-curves`. Not checked by ear | done |
| F2.96 | Copy / paste attributes (effects, adjustments, transform) to other clips | Attribute clipboard in `AppState` (`ClipAttributes`: visual and audio props only, never place, source or markers); Ctrl+Alt+C / context menu copies, Ctrl+Alt+V pastes as one `Batch` (`ApplyClipAttributes`, `pasteAttributes` label), fitted to each target (keyframes past its length dropped, fades clamped), cleared when the document is replaced. Rust: `command/attributes/tests.rs`, `state.rs` tests; Vitest: `features/timeline/menus.test.ts`. Manual check in `pnpm dev` on Windows pending | done |
| F2.97 | Range (in/out) selection on the timeline | I / O set the range at the playhead, Shift+I / Shift+O clear it; `timelineViewStore.range` normalises (an in after the out drops the out, and the reverse), the canvas shades outside the range and draws ruler handles. Vitest: `stores/timelineViewStore.test.ts`, `features/timeline/geometry.test.ts`. Missing: export honouring the range (export arrives in a later stage) | partial |
| F2.98 | Select all clips forward / backward from the playhead | `selectBeyondPlayhead` (`clipsBeyond`, links included even from locked tracks) behind Ctrl+Shift+Right / Ctrl+Shift+Left; adds to the selection. Vitest: `features/timeline/selection.test.ts`. Manual check in `pnpm dev` on Windows pending | done |
| F2.99 | Ripple trim | Ripple-trim toggle in the timeline toolbar (`uiStore.rippleTrim`, persisted); edge trims call `trimClip` with `ripple`, `ripple_followers` moves the later clips on the track (the magnetic main track always ripples); `RippleTrimClip` history label. Rust: `command/arrange/tests.rs`; Vitest: `features/editor/actions.test.ts`. Manual check in `pnpm dev` on Windows pending | done |

### Export (extended)

| ID | Feature | Notes | Status |
|---|---|---|---|
| F2.100 | Export a range (in/out) only | 0650 (`export-extended.md`): optional `range` (start/end flicks) on video and audio targets; video renders frames `floor(start/F)..ceil(end/F)`, audio matched to the sample, end clamped, `invalidRange` issue; export dialog Range row (Whole timeline / Custom, timecode fields, Set from playhead). Engine WARP tests (PSNR against timeline frames, A/V sync, WAV exact), plan and Vitest tests. Not manually tested in `pnpm dev`; once F2.97 lands the dialog can default to in/out | done |
| F2.101 | Save and reuse export presets | 0650: saved presets in `localStorage` `export.userPresets.v1` (`userPresets.ts`, defensive parse); Save as preset… (replace by name after asking), apply, Delete preset in the preset select. Vitest unit and dialog tests. Not manually tested in `pnpm dev` | done |
| F2.102 | Estimated file size | 0390: the export dialog summary shows the estimated size from the plan (video + audio bitrate × duration) and warns when free space is below 1.2 × the estimate; 0650: the estimate follows the export range. | done |
| F2.103 | Animated GIF export | Out of scope (private hobby use): GIF is not a YouTube format | n/a |
| F2.104 | Social presets (vertical 1080×1920, square, etc.) | 0390 Shorts (1080 × 1920) + 0650 Square (default for a 1:1 canvas); output keeps the canvas aspect (choose the canvas preset first). 4:5 and other platforms `n/a` (not YouTube formats). Vitest. Not manually tested in `pnpm dev` | done |
| F2.105 | Video cover / thumbnail: pick a frame or image, add text, embed in file and use in recent projects | 0650: cover from a timeline frame or an image file (jpg/png/webp/bmp), JPEG ≤ 1920 px embedded as an attached-picture stream (mp4 `covr`, faststart kept, A/V unchanged), `coverMissing` / `coverFailed`; on success a home copy in `covers/` becomes the recent entry's `customCover` (unsaved projects: at first save). Engine, recent-store and Vitest dialog tests. Missing: text on the cover (needs the text engine, task 0510); not manually tested in `pnpm dev` (player check of the embedded cover) | partial |

### Platform: macOS

ADR-0010: macOS 13+ on Apple Silicon (`aarch64-apple-darwin`) as a second platform; no Intel build.
Windows stays the primary platform. No Mac is available, so the manual macOS CI job is the gate;
manual checks on a friend's Mac are occasional.

| ID | Feature | Notes | Status |
|---|---|---|---|
| F2.106 | LGPL FFmpeg for macOS (Apple Silicon) | *LGPL.* 0420: our own shared FFmpeg 7.1 arm64 build in CI (no `--enable-gpl`/`nonfree`, VideoToolbox/AudioToolbox, deployment target 13.0, `@rpath` dylibs), published as a release asset and pinned by sha256 in `scripts/ffmpeg.json`; cross-platform `pnpm setup:ffmpeg`, licence check and About notice | missing |
| F2.107 | Cutframe builds, passes its tests and runs on macOS | 0430: `cfg` audit, Metal-only wgpu, CoreAudio feeder priority, macOS paths, `RunEvent::Opened`, ⌘ shortcuts and labels, native app menu (standard Edit items), WKWebView check (needs Safari 16.4+ WebKit); CPU decode | missing |
| F2.108 | Native preview on macOS | ADR-0005 amendment 2026-11-30. 0440: `NSView` + `CAMetalLayer` above the WKWebView, same rect/visibility/pointer contract as Windows, SDR; `frames` as the macOS-only fallback; smoke test `mode=Native backend=Metal`; §7 checks on a real Mac when available | missing |
| F2.109 | Hardware decode with VideoToolbox | 0450: copy-back first, zero copy (`CVPixelBuffer` → `IOSurface` → Metal → wgpu) only if needed. Software fallback for unsupported codecs and profiles, as on Windows | missing |
| F2.110 | Export with VideoToolbox encoders (H.264, HEVC) | *LGPL.* 0460: `h264_videotoolbox` / `hevc_videotoolbox` first in the macOS chain, software VideoToolbox as the fallback, `hvc1` tag; Windows chain unchanged | missing |
| F2.111 | macOS `.dmg` downloads with automatic updates | 0470: manual `macos-latest` CI job, ad-hoc signed `.app` + `.dmg` in the tagged release, `darwin-aarch64` in the one `latest.json` (minisign), bundle-swap install in `updater.rs`, `docs/install-macos.md` ("Open Anyway") | missing |
| F2.112 | Developer ID signing and notarization (optional) | 0480: deferred, the user has not joined the Apple Developer Program (99 USD/year); ad-hoc builds from F2.111 need "Open Anyway" once per install | missing |

---

## Tier 3 — Advanced / pro

### Captions and speech

| ID | Feature | Notes | Status |
|---|---|---|---|
| F3.01 | Auto captions: local speech-to-text with language selection | 0710 (ADR-0011, `captions.md`): whisper.cpp via `whisper-rs` (CPU, portable AVX2 build, `crates/speech`), models downloaded on first use after consent (accurate = large-v3-turbo q5_0, fast = small q8_0; resumable, SHA-256 checked, deletable), timeline mix at 16 kHz mono, DTW word times, language list with auto-detect; job with stages downloadingModel / extractingAudio / transcribing, cancel, one `addCaptions` undo step on a new caption track; Auto captions dialog with presets, characters per line, position, progress. Tests: speech unit tests, src-tauri download/job tests, Vitest (`TranscriptionDialog.test.tsx`). Missing: Polish quality, word timing and 5-minute speed not measured (needs a CC0 Polish speech fixture for the ignored tests); Not manually tested in `pnpm dev` | partial |
| F3.02 | Caption editor: list of lines, edit text, timing, split/merge lines | 0710: Captions tab next to Media: rows with start/end timecodes (`trimClip`), inline text (`setText` with word re-timing), split at the caret (`splitCaption`, UTF-8 byte offset, Ctrl+Shift+Enter), merge (`mergeCaptions`, Ctrl+M), delete, click to seek; timeline split and trim keep word times. app-core tests and proptests, Vitest (`CaptionsPanel.test.tsx`). Not manually tested in `pnpm dev` | done |
| F3.03 | Batch styling of all captions; caption style presets | 0710: inspector "Apply to all captions on this track" (one `setTextStyle` over the track) and five presets as `TextStyle` data (Clean, Bold outline, Box, Yellow karaoke, Shorts pop) in the inspector and the Auto captions dialog. Vitest (`CaptionInspector.test.tsx`, `presets.test.ts`). Not manually tested in `pnpm dev` | done |
| F3.04 | Word-level highlight (karaoke-style) captions | Needs word timestamps. 0710: `CaptionWord` times on caption clips (from transcription or ASS `\k`), `TextStyle.highlight` (word colour, optional box); the plan passes the active word as a fill span, no reflow; inspector Highlight section. Plan tests, raster test, golden `text_karaoke.png`, Vitest. Not manually tested in `pnpm dev` | done |
| F3.05 | Import subtitles (SRT, ASS, LRC) | 0710: pure parsers in `app_core::subtitles` (UTF-8/UTF-16/Windows-1250 decode, ASS karaoke and style subset, LRC offset), File → Import subtitles… as one `importSubtitles` undo step with a skipped-lines toast. Parser tests with Polish fixtures, Vitest. Not manually tested in `pnpm dev` | done |
| F3.06 | Export subtitles (SRT, TXT) and burn-in on export | 0710: SRT/TXT writers (round-trip proptest), export from the Captions panel, the caption track menu and File → Export subtitles… (SRT); burn-in is the normal render of visible caption tracks (hidden tracks are not burned in), shown as a line in the export dialog. app-core and plan tests, Vitest. Not manually tested in `pnpm dev` | done |
| F3.07 | Bilingual captions / translation | Out of scope (private hobby use): niche, needs a model or online service. Was: Model or online service | n/a |
| F3.08 | Lyrics recognition on music | Out of scope (private hobby use): niche, needs a model. Was: Model | n/a |
| F3.09 | Text-to-speech from a text clip | Model / OS voices | ? |
| F3.10 | Transcript-based editing: delete words in the transcript to cut the video | | ? |
| F3.11 | Remove filler words | | ? |
| F3.12 | Auto remove silences / pauses | No model needed (energy detection) | ? |

### Pro audio

| ID | Feature | Notes | Status |
|---|---|---|---|
| F3.13 | Loudness normalisation to a target (LUFS) | 0611 (design `audio-polish.md`): EBU R128 via `ebur128`; Loudness panel measures the whole timeline (`measureLoudness` job: integrated, LRA, true peak) against -14 LUFS and offers "Set master to -14 LUFS" (one master-volume edit, no automatic normalisation); export result shows the measured loudness. Tests: EBU Tech 3341/3342 cases, Vitest. Not manually tested in `pnpm dev` | partial |
| F3.14 | Noise reduction | DSP or model | ? |
| F3.15 | Voice enhancement | | ? |
| F3.16 | Automatic ducking (music lowers under voice) | | ? |
| F3.17 | Voice changer / voice effects (pitch, robot, echo, reverb, telephone, chipmunk, monster) | | ? |
| F3.18 | Equaliser | | ? |
| F3.19 | Compressor / limiter | 0611: master true-peak limiter (-1 dBTP, 8x oversampled detection, look-ahead read ahead so no A/V offset), shared by preview and export, switch in the master popover (`setMasterLimiter`, on by default). Tests: ceiling at 44.1/48/96 kHz against a 32x reference, transparency below the threshold, allocation test. No clip compressor. Not manually tested in `pnpm dev` | partial |
| F3.20 | Automatic beat detection on music | | ? |
| F3.21 | Auto-cut to the beat (place cuts on beat markers) | | ? |
| F3.22 | Audio fade curve shapes | | ? |
| F3.23 | Vocal / instrumental separation | Out of scope (private hobby use): heavy ML model for little gain. Was: Model | n/a |
| F3.24 | Audio mixer panel | | ? |

### Pro colour

| ID | Feature | Notes | Status |
|---|---|---|---|
| F3.25 | HSL: per-hue-range hue/saturation/lightness | | ? |
| F3.26 | Curves: master, R, G, B, hue-vs-sat, etc. | | ? |
| F3.27 | Colour wheels: lift, gamma, gain, offset | Out of scope (private hobby use): pro grading | n/a |
| F3.28 | Scopes: waveform, vectorscope, histogram, RGB parade | Out of scope (private hobby use): pro grading | n/a |
| F3.29 | Colour match between clips | Out of scope (private hobby use): pro grading | n/a |
| F3.30 | 10-bit (and higher) internal pipeline | Render graph | ? |
| F3.32 | HDR export | Out of scope (private hobby use): YouTube delivery stays SDR | n/a |
| F3.33 | Colour-space aware pipeline (Rec.709, sRGB, Display P3) | Out of scope (private hobby use): wide-gamut delivery not needed; Rec.709 only. Was: ADR | n/a |

### Motion and image processing

| ID | Feature | Notes | Status |
|---|---|---|---|
| F3.34 | Video stabilisation (strength levels) | Analysis job | ? |
| F3.35 | Smooth slow motion (optical-flow frame interpolation) | | ? |
| F3.36 | Frame blending for speed changes | | ? |
| F3.37 | Motion blur | | ? |
| F3.38 | Motion tracking: attach text/sticker/effect to a moving object | 0766: inspector "Track object" + a box dragged on the preview (real mouse through the native preview checked); `vision::region` NCC tracker (grey pyramid, adaptive template, scale search) tracks both ways, ~1-2.6 ms per step; objects stored per media (schema v15). "Follow" in Transform bakes position keys of a title/sticker/shape/PiP clip (offset kept, shared `app_core::placement`); any clip effect with a point param can follow. Tests: vision region tests, app-core placement/follow property tests and commands, src-tauri job tests, Vitest, e2e `18-object-tracking.spec.ts` (fixture + Mixkit `315-720.mp4`). Missing: tracking stops after 0.5 s of occlusion/turning away (partial cover reported); no live link (re-run Follow after trims); macOS not run in CI yet | done |
| F3.39 | Tracked privacy blur (follow a face/plate) | 0765 (faces): inspector "Blur faces" analyses the clip in the background (YuNet ONNX via `tract-onnx`, ADR-0013, crate `vision`; IoU tracker with gap bridging, smoothing, short/flickering tracks dropped) and adds one keyframed `privacy-blur` per face (blur or mosaic, up to 8) as one undo step (`AddFaceBlurs`); detections cached per media (`faces-v1.json`). Tests: `vision` detection/tracker tests, app-core `tracking` + `AddFaceBlurs`, src-tauri job tests with the real model, golden `privacy-blur-keyframed`, e2e `17-face-blur.spec.ts` (committed fixture + Mixkit clips in `CUTFRAME_TEST_MEDIA\faces`). Any region (plates, objects): 0766 "Track object" then Blur on the tracked object | done |
| F3.40 | Auto reframe to another aspect ratio following the subject | | ? |
| F3.41 | Scene detection: auto split a clip at scene cuts | | ? |
| F3.42 | Video denoise | | ? |
| F3.43 | Deflicker | Out of scope (private hobby use): pro footage repair | n/a |
| F3.44 | Lens distortion correction | Out of scope (private hobby use): pro footage repair | n/a |

### Performance

| ID | Feature | Notes | Status |
|---|---|---|---|
| F3.46 | Proxy media: generate, toggle, auto-use for 4K / heavy codecs | 0700 (`performance.md` §4): H.264 proxies up to 1920 px (LGPL encoders with the OS software fallback, GOP 10, exact source timestamps, no audio), made automatically for video above 1080p and heavy codecs or by hand from the media bin; *Use proxies* in the preview quality menu, "Proxy" badge, shared size limit (20 GB) with LRU clean-up. Only the preview can read them (`ReaderPool::for_preview`); export, stills and analysis cannot (red/blue test). Not in the project file, no undo step. Exact frame after a 4K HEVC seek, p95 on the Iris Xe: 657 → 50 ms (iPhone 4K30), 606 → 47 ms (Android 4K60). Engine, shell and Vitest tests, `21-performance.spec.ts`. Not manually tested on a Mac | done |
| F3.47 | Render cache: pre-render heavy timeline sections | 0700 (`performance.md` §4.4): heavy sections are rendered from the originals in pieces of up to 5 s when idle or with *Render preview*, named by a hash of what is drawn (undo and redo hit again), shown only while playing forward at 1x or 2x; orange/blue/green strip under the ruler. Iris Xe, five 4K HEVC layers with three effects: 310 → 2 dropped frames in 9 s; usually one frame drops at a 5 s boundary. Proptests, live-against-cached test, Vitest, `21-performance.spec.ts`. Not manually tested on a Mac | done |
| F3.48 | Background analysis jobs queue (waveforms, proxies, stabilisation, transcription) | 0700 (`performance.md` §3): kinds with their own policy, priorities, per-kind limits, one lane for proxies and rendered previews that yields to playback, export, recording and edits, dedupe, `listJobs` / `jobs-changed`; transcription, face blur and object tracking moved onto it with their IPC unchanged; job list with Cancel in the top bar. Stabilisation does not exist yet (task 0770). Rust and Vitest tests, `21-performance.spec.ts` | done |
| F3.49 | Smooth editing of long timelines (1h+, hundreds of clips) | 0700 (`performance.md` §5): benchmark with a generated 1 h project (`long_timeline`). Clips are shared between the project and its history: 500 trims hold 5 MB instead of 256 MB; edits at 500 clips p95 0.3–0.5 ms; a clip edit no longer re-renders the timeline's React components. At 500 clips all targets are met; at 1,000 clips an edit can pass 1 ms, and state + JSON takes up to 6.5 ms (target 4) for 1.04 MB (target 1) | done |
| F3.50 | Memory and GPU budget management with graceful degradation | 0700 (`performance.md` §6): limits for caches and readers by adapter, video memory and RAM (`engine::budget`), video-memory pressure from DXGI with four steps of degradation and recovery, checked on both GPUs with a forced budget; memory, readers and per-step times in the present-rate log. macOS has no reading and keeps fixed limits | done |

### Pro editing workflow

| ID | Feature | Notes | Status |
|---|---|---|---|
| F3.51 | Insert vs overwrite edits; three-point editing | Out of scope (private hobby use): pro editing workflow | n/a |
| F3.52 | Roll, slip and slide edits | Out of scope (private hobby use): pro editing workflow | n/a |
| F3.53 | Timecode entry for move/seek ("+1:00" style) | Out of scope (private hobby use): pro editing workflow | n/a |
| F3.54 | Customisable keyboard shortcuts with presets resembling other popular editors | Out of scope (private hobby use): pro editing workflow; default shortcuts are enough | n/a |
| F3.55 | Media folders/bins, tags, ratings | Out of scope (private hobby use): one-person projects do not need tags or ratings | n/a |
| F3.56 | Multiple timelines/sequences in one project | Out of scope (private hobby use): one video per project | n/a |
| F3.57 | Multicam editing (sync by audio, switch angles) | Out of scope (private hobby use): rare in hobby recording; audio sync (F3.58) stays | n/a |
| F3.58 | Sync clips by audio waveform | | ? |
| F3.59 | Project versions / snapshots | | ? |
| F3.60 | Collect files: copy project + all media into a folder (archive) | | ? |
| F3.61 | Interchange: import/export OpenTimelineIO / FCPXML / EDL | Out of scope (private hobby use): no other NLE to exchange projects with | n/a |
| F3.62 | Screen recording built into the app | Out of scope (private hobby use): use OBS | n/a |
| F3.63 | Webcam recording built into the app | Out of scope (private hobby use): use OBS | n/a |
| F3.64 | Teleprompter for voiceover/webcam recording | Out of scope (private hobby use): use OBS or a dedicated teleprompter app | n/a |

### Pro export

| ID | Feature | Notes | Status |
|---|---|---|---|
| F3.65 | ProRes / DNxHR export (MOV) | Out of scope (private hobby use): pro delivery format; YouTube takes H.264/HEVC. Was: FFmpeg native encoders, LGPL-safe | n/a |
| F3.66 | AV1 export | Out of scope (private hobby use): pro delivery format; YouTube takes H.264/HEVC. Was: Hardware AV1 or SVT-AV1 (BSD) | n/a |
| F3.67 | VP9 / WebM export | Out of scope (private hobby use): pro delivery format; YouTube takes H.264/HEVC. Was: libvpx (BSD) | n/a |
| F3.68 | Export with transparent background (ProRes 4444, WebM alpha, PNG sequence) | Out of scope (private hobby use): pro delivery format | n/a |
| F3.69 | Image sequence export | Out of scope (private hobby use): pro delivery format | n/a |
| F3.70 | Export queue / batch export | Out of scope (private hobby use): one video at a time | n/a |
| F3.71 | Higher frame rates (120 fps) and up to 8K | Out of scope (private hobby use): beyond YouTube hobby needs | n/a |
| F3.72 | Audio stems export (per track) | Out of scope (private hobby use): pro delivery format | n/a |
| F3.73 | Chapter markers embedded in MP4 | Out of scope (private hobby use): YouTube chapters come from the description | n/a |

### Localisation and accessibility

| ID | Feature | Notes | Status |
|---|---|---|---|
| F3.74 | Polish UI locale | `ui/src/i18n/pl.ts` typed as `Translations` (a missing key is a type error) plus a Vitest key-parity test; Polish plurals via `Intl.PluralRules` (`count`); GPL notice kept in English. Not manually tested in `pnpm dev` | done |
| F3.75 | Keyboard-only operation of all panels | Panels are tab-reachable (media bin listbox with roving focus, captions rows/fields, inspector native fields, history and marker buttons, track-header buttons, transport) and dialogs/menus are Radix. Timeline gained a pointer-free path: `D` selects the clip under the playhead (repeated presses cycle stacked clips and their link groups), `Alt`+arrows nudge the selection by a frame or a track, and "Replace media…" is in the Edit menu. Covered by Vitest (`selection`, `navActions`, `editActions`, `actions`). Not manually tested in `pnpm dev` | done |
| F3.76 | Screen-reader labels; high-contrast / UI scale options | Out of scope (private hobby use): single known user | n/a |

---

## Tier 4 — Smart / AI features

Every row here needs a model ADR (licence, size, download vs bundle, CPU/GPU cost, offline).

| ID | Feature | Notes | Status |
|---|---|---|---|
| F4.01 | Background removal for people (auto cutout) | Model | ? |
| F4.02 | Custom cutout: click/brush to select an object, track it through the clip | Model (segmentation) | ? |
| F4.03 | Object removal from video (inpainting) | Model | ? |
| F4.04 | Auto colour correction / auto enhance | Model or heuristics | ? |
| F4.05 | Video upscaling / quality enhancement | Model | ? |
| F4.06 | AI relighting | Model | ? |
| F4.07 | Face retouch (smooth skin, whiten teeth, reshape) and makeup | Model (face landmarks) | ? |
| F4.08 | Body reshape | Model | ? |
| F4.09 | Body effects that follow a person (outline, glow, trail) | Model (segmentation) | ? |
| F4.10 | Style transfer / cartoon / anime effects | Model | ? |
| F4.11 | Eye-contact correction | Model | ? |
| F4.12 | Auto highlights: turn a long video into short clips | Model | ? |
| F4.13 | Smart auto-edit: build a cut from selected media and music | Model | ? |
| F4.14 | Script-to-video (generate a video draft from text) | Model + content | ? |
| F4.15 | AI image / sticker generation | Model, likely online | ? |
| F4.16 | AI music generation | Model, likely online | ? |
| F4.17 | Voice cloning for TTS | Model; consent/legal review | ? |
| F4.18 | AI dubbing / translation with lip-sync | Model | ? |
| F4.19 | AI avatars / talking presenters | Model + content | ? |
| F4.20 | AI-written titles, descriptions, hashtags | LLM | ? |
| F4.21 | Smart cover/thumbnail suggestion | Model | ? |

---

## Tier 5 — Ecosystem and online

Mostly product, legal and infrastructure decisions; several may end up `n/a`.

| ID | Feature | Notes | Status |
|---|---|---|---|
| F5.01 | Template library: apply a template and swap in own media | Content + template format ADR | ? |
| F5.02 | Create and share own templates | | ? |
| F5.03 | Downloadable asset packs (effects, fonts, stickers, transitions) | Content + CDN | ? |
| F5.04 | Stock video / photo library | Content | ? |
| F5.05 | Brand kit (logos, colours, fonts) | | ? |
| F5.06 | User accounts / sign-in | | ? |
| F5.07 | Cloud storage and project sync across devices | | ? |
| F5.08 | Team spaces, shared projects, review comments on the timeline | | ? |
| F5.09 | Direct publishing to social/video platforms | | ? |
| F5.10 | Subscription / licensing for premium features | | ? |
| F5.11 | Mobile or web companion app | | ? |
| F5.12 | Third-party plugin / effect SDK | Effects-as-data makes this feasible | ? |
| F5.13 | Opt-in crash reporting and usage telemetry | Privacy review | ? |
