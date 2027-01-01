# 01 — System context

> **Audience:** every agent. What runs, on which thread, which window draws what, where state lives
> on disk, and how the app starts and stops.

---

## 1. The running system

Cutframe is a single desktop process. There is no server, no account and no network access at run
time; the only external component is the FFmpeg DLL set shipped next to the executable.

```mermaid
flowchart TB
  user["User"] -->|"mouse, keyboard, file drop"| webview["WebView2 — React UI"]
  webview -->|"invoke / listen over IPC"| shell["Rust shell: commands, events, jobs"]
  shell --> core["app-core: Project, Document, Command"]
  shell --> engine["engine: FFmpeg media, wgpu preview"]
  engine -->|"D3D12 present"| child["native preview window (Win32 child of main)"]
  engine -->|"JPEG, waveform bytes"| proto["media:// protocol"]
  proto -->|"img / fetch"| webview
  shell -->|"read, write, rename"| disk["project files, app data, cache"]
```

The UI never sees a video frame as JSON. It receives project state as JSON over IPC and pixels as
binary over `media://`; the preview itself is painted by the GPU into a native child window that the
DOM must not cover (ADR-0005).

### 1.1 The MCP connector (tasks 0900/0910/0920/1020, design `mcp-server.md`)

An AI client (Claude Desktop, Claude Code, ChatGPT/Codex, Cursor, Antigravity, Gemini CLI, Grok
Build) does not talk to the GUI directly. One-click (`src-tauri/src/mcp/clients.rs`) and manual
configurations launch `cutframe --mcp`, the **same executable** in a second, windowless
process mode; the Claude Desktop `.mcpb` extension bundle (`packaging/mcpb/`, task 1020) carries the
standalone `cutframe-mcp` binary from `crates/mcp` with the same stdio server. Both speak MCP
JSON-RPC over stdio to the client and forward each `tools/call` over an authenticated local bridge
to the running app (`src-tauri/src/mcp/`).

```mermaid
flowchart LR
  client["AI client (MCP host)"] -- "JSON-RPC over stdio" --> mcp["cutframe --mcp (no Tauri, no window)"]
  mcp -- "Named Pipe / Unix socket + token" --> bridge["MCP bridge thread in the GUI"]
  bridge -- "dispatch → AppState::edit" --> doc["Document: commands, undo/redo"]
  doc -- "project-changed" --> ui["React UI"]
  bridge -- "mcp-status-changed" --> ui
```

- The bridge listens on `\\.\pipe\cutframe-mcp-<pid>` (Windows) or
  `<app-data>/mcp-<pid>.sock` (macOS, socket) and is **off by default**. `mcp.json` in the app
  config folder keeps the user's choice; the Preferences "AI connector" tab toggles it.
- The endpoint and a per-session token are written to `<app-data>/mcp-session.json`, which
  `cutframe --mcp` reads. A caller without the token is rejected, and the file is removed when the
  GUI exits, so a client started afterwards reports "Cutframe is not running" instead of hanging on
  a dead pipe.
- Tool calls are ordinary commands on the main thread through `AppState`; they emit
  `project-changed` and become undo entries exactly like UI edits. Frames for the vision-capable
  tools (`capture_frame_at`) are rendered offscreen and returned as MCP image content, never over
  Tauri IPC. `capture_media_frames` decodes a media file in software on a below-normal thread, without
  the preview's readers; both stop when the client disconnects (`mcp-server.md` §6.6).
- The local AI tools (search by content, auto enhance, covers, cutouts, object removal) start the jobs of the
  editor's own buttons and never download a model (`mcp-server.md` §6.7).
- The text tools reach the whole `TextStyle`, the fonts and the bundled styles and templates
  (`crates/app-core/src/text/library.json`, the same data as the Library's Text tab; `mcp-server.md` §6.8).
- The sound tools measure and mix for a client that cannot hear: beats, loudness, noise, ducking (`mcp-server.md` §6.9).
- The tools cover a whole edit, from `new_project` and import to export and save. They share
  `pub(crate)` helpers with the IPC commands (`src-tauri/src/ipc/commands.rs`), so both build the
  same model command. Seconds exist only in `src-tauri/src/mcp/handlers.rs` and its modules. The
  catalog, the table of tools and commands, and what is not covered are in `mcp-server.md` §6.2.

## 2. Windows

| Window | Created by | Draws | Notes |
|---|---|---|---|
| `main` | `tauri.conf.json` | the whole UI | WebView2; `dragDropEnabled`, size restored by `tauri-plugin-window-state` |
| preview child | `Preview::create` → `preview/windows.rs` | wgpu surface | an owned Win32 child of `main`, hidden until asked, moved to the rectangle the UI reports |

The child window is created during `setup`, on the main thread, before `AppState` exists. It has no
DOM and no menu; it is positioned in physical pixels relative to the webview's top-left corner. DOM
overlays cannot appear above it, which is why every dialog and menu that may overlap the preview
hides it first (`usePreviewOccluder`, [07](07-preview-and-render.md) §6).

## 3. Threads

```mermaid
flowchart LR
  main["main / event loop: UI events, IPC handlers, model edits, Win32 calls"]
  render["preview-render thread: wgpu device, surface, present loop"]
  handlers["media:// handler threads x2: parse, cache hits, queue"]
  workers["job pool: clamp(cores/4, 1, 3) workers, two priority queues"]
  auto["autosave thread: interval ticks, writes recovery files"]
  ticker["progress ticker: 10 Hz job-progress"]
  feeder["audio-feeder: cpal stream, readers, mixer"]
  audio["audio callback, real-time"]
  export["export thread, below normal: offline render, NV12, copy; workers export-encoder (encode, mux) and export-audio (mix, AAC)"]
  main -- "crossbeam messages" --> render
  handlers -- "queue a generation on a miss" --> workers
  workers -- "edit through the host lock" --> main
  main -- "SaveSnapshot (brief lock)" --> auto
  workers -- "publish progress" --> ticker
  main -- "transport commands" --> feeder
  feeder -- "rtrb ring" --> audio
  audio -. "sample clock" .-> render
  main -- "start_export: snapshot" --> export
  export -- "frame_done, stage" --> ticker
```

| Thread | Owns | Rules |
|---|---|---|
| Main | Tauri event loop, `AppState`, the `Document`, all Win32 window calls | never blocks on disk or decode; a model edit must stay in the millisecond range |
| `preview-render` | `GpuContext`, the surface, the render loop | no Tauri types; survives device loss by recreating the context |
| `media://` handlers (2) | request parsing, cache hits, responder wiring | a miss hands the work to the pool and waits on a channel, not on a thread of its own |
| job pool | import, relink, preview prefetch, media check | one job = one `JobId`; progress at most 10 Hz; edits land only when no gesture is open |
| autosave | recovery files | takes a `SaveSnapshot` under a short document lock, writes outside it; a stuck disk delays at most 2 s of shutdown |
| `job-derived` | proxies and rendered previews, one at a time | below-normal priority; waits during playback, video export, recording, GPU memory pressure and 1 s after an edit or seek ([05](05-ipc-contract.md) §8) |
| progress ticker | `job-progress` and `jobs-changed` emission | coalesces progress so a fast job cannot flood IPC |
| `audio-feeder` | the `cpal` stream, audio readers, the mixer | may allocate and do I/O; above-normal priority ([09](09-audio-and-playback.md)) |
| audio callback | the device buffer, the clock samples | no allocation, locks or I/O (ADR-0004); a counting-allocator test enforces it |
| `export` (one at a time) and `encoder-probe` | the export's `OfflineRenderer`, its readers (at most 4, 2 hardware), NV12 pass, encoders, AAC, muxer; the session's encoder test encodes | own job threads (`JobManager::start_long`); `export` runs at below-normal priority, with its readers, runs a video export's encode + mux and its audio mix + AAC on two scoped workers (`export-encoder`, `export-audio`, same priority) so the stages overlap, keeps the system awake (`SetThreadExecutionState`) and throttles to 20 frames/s while the preview plays; shares only the device and queue with the preview ([06](06-media-pipeline.md) §11) |

Threads exist only for the preview, playback audio, `media://`, jobs, export and autosave. Everything the user does to the
project is a synchronous command on the main thread, applied to a clone and swapped in on success
([03](03-edit-model.md)).

## 4. App state and the snapshot chain

One `AppState` is managed by Tauri and holds:

- the `Document` (model + history) behind a `std::sync::Mutex`, together with the session-wide
  revision counter (one lock, so a state and its revision always match);
- `Preview` (handle to the preview thread and the visibility/rect inputs);
- `PreferencesState` (current values, file path, cache root, write lock);
- `RecentStore` (home screen list, covers folder, its own async lock);
- `RecoveryStore` (this session's id and lock);
- `JobManager` (the shared pool) and `Previews` (`Arc`, shared with `media://`);
- the clip clipboard, the media statuses of this session and the autosave handle.

The launch path is separate managed state (`launch::LaunchFile`), registered before `setup`: macOS
delivers a file opened from Finder through `RunEvent::Opened`, at launch even before `setup` runs.

Every published state is an `Arc<Project>` stored in an `ArcSwap`. Readers (engine, jobs,
`media://`) take the latest snapshot without locking; the writer (the main thread) swaps it after a
successful edit. The revision grows monotonically for the whole process, never reset by opening or
creating a project ([05](05-ipc-contract.md) §5).

## 5. Files on disk

```mermaid
flowchart LR
  subgraph project["anywhere the user chooses"]
    pf["My video.cutframe"]
    bak["My video.cutframe.v2.bak"]
  end
  subgraph config["app_config_dir — roaming"]
    prefs["preferences.json"]
  end
  subgraph data["app_data_dir — roaming"]
    recent["recent.json"]
    covers["covers/&lt;hash&gt;.jpg"]
    rec["recovery/&lt;uuid&gt;.json + .lock"]
  end
  subgraph cache["cache root — local"]
    media["media/v1/&lt;hash&gt;/{poster.jpg,filmstrip-N.jpg,waveform.bin}"]
  end
  subgraph logs["app_log_dir — local"]
    log["cutframe.YYYY-MM-DD.log"]
  end
```

| Path | Written by | Contents |
|---|---|---|
| `<name>.cutframe` | Save / Save As | the project JSON, current `schemaVersion` ([04](04-persistence-and-lifecycle.md)) |
| `<name>.cutframe.v<n>.bak` | the first save over a file of an older schema | the untouched older file, never overwritten |
| `preferences.json` | Preferences → Save | `schemaVersion`, autosave interval, image/transition defaults, UI language, cache folder, favourite effect ids |
| `recent.json` | open, save, duplicate | at most 30 entries, newest first |
| `covers/<hash>.jpg` | home screen, on demand | a copy of the first poster, outside the cache so Clear cache never blanks the home screen |
| `recovery/<uuid>.json` | autosave | project snapshot + metadata in one file |
| `recovery/<uuid>.lock` | the running session | held open for the process lifetime; an unlocked lock file marks a crashed session |
| `<cache root>/media/v1/…` | preview generation | content-addressed products; LRU eviction at 2 GiB |
| `logs/cutframe.<date>.log` | `tracing` (`logging.rs`), from the first line of `run` | `%LOCALAPPDATA%\app.cutframe.editor\logs`; daily files, the newest 7 kept; filter from `RUST_LOG`, default `info` (GPU internals `warn`); IPC failures and panics included. `openLogsFolder` opens it in Explorer |

The cache root is `<cacheDir or app_cache_dir>/cutframe-cache`, so Clear cache can only ever delete
inside a folder this app created. Editor panel sizes live in WebView `localStorage`, not on disk in
the Rust sense ([04](04-persistence-and-lifecycle.md) §7).

### The `e2e` build

`src-tauri` has a cargo feature `e2e` (off by default; built only by the e2e scripts, never by
`release.yml`) for scripted and AI-driven end-to-end tests ([design](../design/e2e-testing.md),
`src-tauri/src/e2e.rs`). With it, `CUTFRAME_DATA_DIR=<dir>` (a relative path is taken from the
working directory) moves every per-user folder under `<dir>` through Tauri's
`app.appDirectoriesOverride`, set on the context before the app is built, so Tauri, the
window-state plugin and the WebView2 profile all follow:

| Folder | Normal build | e2e build with `CUTFRAME_DATA_DIR` |
|---|---|---|
| `app_config_dir` (`preferences.json`, window state) | `%APPDATA%\app.cutframe.editor` | `<dir>\config` |
| `app_data_dir` (`recent.json`, `covers/`, `recovery/`, imported fonts, speech models) | `%APPDATA%\app.cutframe.editor` | `<dir>\data` |
| `app_local_data_dir` (WebView2 user data, `localStorage`) | `%LOCALAPPDATA%\app.cutframe.editor` | `<dir>\local` |
| `app_cache_dir` (default cache root) | `%LOCALAPPDATA%\app.cutframe.editor` | `<dir>\cache` |
| log folder (`logging.rs`, opened before Tauri starts) | `%LOCALAPPDATA%\app.cutframe.editor\logs` | `<dir>\logs` |

Its own WebView2 profile also lets the test app's `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` (the CDP
port) take effect while the user's app runs: WebView2 shares one browser process per profile, so the
arguments only apply to a profile no other running app uses. The e2e build
also never registers the single-instance plugin and `checkForUpdate` always answers `unavailable`
(no network). Without the feature `CUTFRAME_DATA_DIR` is ignored (unit test in `e2e.rs`). The preview
readback the specs use is the existing `media://…/preview/frame?w=&h=` route
([07](07-preview-and-render.md) §7); the UI-side hooks (`VITE_E2E`, `window.__cutframeE2E`) are in
[08](08-ui-architecture.md).

## 6. Start-up

The order matters and is enforced by `src-tauri/src/lib.rs:143`:

```mermaid
sequenceDiagram
  participant OS
  participant Rust as Rust main
  participant Shell as Tauri setup
  participant UI as React
  OS->>Rust: launch (maybe with a project path)
  Rust->>Rust: tracing (stdout + log file, panic hook), ffmpeg_check (release: exit 6 if not LGPL)
  Rust->>Rust: debug build exports bindings.ts
  alt --smoke-test
    Rust->>Rust: start watchdog (90 s hard limit)
  else normal
    Rust->>Rust: single-instance plugin (not for smoke test)
  end
  Rust->>Shell: dialog, updater, window-state plugins, IPC, media://, setup
  Shell->>Shell: Preview::create (main thread, child window hidden)
  Shell->>Shell: Preferences, RecentStore, RecoveryStore, JobManager, cache, Autosaver
  Shell->>Shell: effect packages (effects/ read once, immutable catalogue)
  Shell->>UI: manage AppState, then the webview loads
  UI->>Rust: subscribe to events, cancelGesture, getProject + getAppInfo
  UI->>Rust: takeLaunchPath, recovery entry visible only if none is open
  UI->>UI: editor or home screen
```

Details that are easy to break:

- The single-instance plugin is registered **first** in the builder, so a second process hands its
  arguments over and exits inside the plugin, before `setup` takes a recovery lock or reads
  preferences. It is skipped for `--smoke-test` and in the `e2e` build and, in debug builds, enabled
  only with `CUTFRAME_SINGLE_INSTANCE=1` (otherwise `pnpm dev` would forward to an installed build).
- A second launch brings the main window forward and emits `open-file-requested` with the path; the
  UI treats it like File → Open, after the unsaved-changes prompt. On macOS the system sends files
  to the running app instead (`RunEvent::Opened`): before the UI has called `take_launch_path` the
  file becomes the launch path, afterwards it goes out as `open-file-requested` like a second launch.
- macOS has a native menu bar (`macos_menu.rs`): Tauri's default menu (About, Services, Hide, Edit
  with the predefined Undo/Redo/Cut/Copy/Paste/Select All that WKWebView text fields need, View,
  Window) with Quit (⌘Q) replaced by an item that closes the main window, so it goes through the
  `quit-requested` flow. The Dock's Quit still terminates directly (Tauri cannot intercept
  `terminate:`); autosave recovery covers it.
- The preview window exists before the UI loads. It starts hidden and 1×1, so it cannot cover a
  start screen drawn by the webview.
- The `effects/` folder is read once, synchronously, in `setup` before `AppState` and the
  `media://` server exist (`src-tauri/src/effects.rs`): the parsed manifests and shader texts go
  into one immutable `Arc<EffectCatalog>`. A package that fails to parse is logged and skipped, never
  a start-up failure; a missing folder gives an empty library.
- `--smoke-test` replaces a normal session: a watchdog kills the process after 90 s, the engine must
  present 30 frames within 20 s of the window being shown, and the process exits with the outcome
  code CI checks.

## 7. Shutdown

`WindowEvent::CloseRequested` on `main` checks `AppState::is_dirty`. A clean project closes
immediately, even if the webview is unresponsive. A dirty one emits `quit-requested` and prevents the
close; the UI asks Save / Don't save / Cancel and calls `confirm-close` only for the first two. When
the window is destroyed, the autosave thread deletes this session's recovery envelope and lock, and
the process waits at most 2 s for it. A crash skips this, which is exactly what makes the recovery
prompt appear on the next start.

`restartApp` (after the same prompt) shuts the autosave down itself: before a plain restart, or, when
an update is ready, in the updater's exit hook right before the NSIS installer starts and the process
exits (Windows), or after the new bundle has been swapped in, before the restart (macOS)
([05](05-ipc-contract.md) §4.5).

## 8. What exists today

| Area | State |
|---|---|
| Project model, undo/redo, gestures, timeline editing | implemented |
| Media import, probe, posters, filmstrips, waveforms, relink | implemented |
| Native preview of the composed timeline at the playhead (render graph, hardware decode, HDR tone map, `seek`) | implemented (task 0320) |
| Project files, autosave, recovery, recent list, preferences | implemented |
| Playback with audio, transport, A/V sync | implemented (task 0330) |
| Video export (MP4, H.264/HEVC, AAC; encoder probe and fallback; backend and IPC) | implemented (task 0390); the export dialog (UI) follows |
| Skimming and source preview, effects | **Target** (`docs/design/playback.md`, `render-graph.md`) |
| Updater: check, download, install on restart (backend, `updater.rs`) | implemented on Windows (NSIS installer) and macOS (bundle swap in place, task 0470; not tested on a real Mac); signed artifacts + one `latest.json` for both platforms in `release.yml` (`docs/updates.md`); release key: user step. Code signing: dropped on Windows (ADR-0001 amendment); macOS is ad-hoc signed, not notarized (`docs/install-macos.md`) |

## Links

- [ADR-0004 — Threading and model ownership](../adr/0004-threading-and-model-ownership.md)
- [ADR-0005 — Preview presentation](../adr/0005-preview-presentation-per-platform.md)
- [diagrams/010 — Start-up and shutdown](diagrams/010-startup-and-shutdown.md)
- [04 — Persistence and lifecycle](04-persistence-and-lifecycle.md)
- [07 — Preview and render](07-preview-and-render.md)
