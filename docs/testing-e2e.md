# End-to-end and AI-driven testing (Windows)

How to run the end-to-end suite, how an agent explores the running app with Playwright MCP, and
the checklist for what only the real screen shows. Design: [e2e-testing](design/e2e-testing.md)
(task 0490). Windows only; macOS is not tested end to end.

## 1. What is where

| Piece | Where |
|---|---|
| Rust test hooks: cargo feature `e2e` (`CUTFRAME_DATA_DIR`, no update check, no single instance) | `src-tauri/src/e2e.rs`, [architecture 01](architecture/01-system-context.md) |
| UI test hooks: `VITE_E2E=1`, `window.__cutframeE2E` (dialog queue, timeline geometry, snapshot, playhead, preview layout, render cache), `data-testid`s | `ui/src/e2e/`, `ui/src/lib/dialogs.ts`, [architecture 08](architecture/08-ui-architecture.md) |
| Playwright Test suite (`@playwright/test`, exact version in `e2e/package.json`) | `e2e/` (workspace package `@cutframe/e2e`) |
| Runner behind `pnpm e2e` / `pnpm e2e:app` | `e2e/run.ts` (run by Node directly, no build step) |
| Results, screenshots, preview readbacks, app logs (git-ignored) | `e2e/results/` |

### The e2e build

`pnpm e2e` and `pnpm e2e:app` first build the app the way the tests need it:

1. `pnpm gen:licenses` (the About dialog imports the generated notices);
2. the UI with `VITE_E2E=1` into `target/e2e/ui/` (not `ui/dist/`);
3. `tauri build --debug --no-bundle --features e2e --config e2e/tauri.e2e.conf.json` with
   `CARGO_TARGET_DIR=target/e2e`, giving `target/e2e/debug/cutframe.exe`.

**Debug profile**, because it builds in a fraction of the release time (no thin LTO, no single
codegen unit) and the workspace's `profile.dev` already compiles dependencies (FFmpeg bindings,
wgpu, decoders) at `opt-level = 3`, so decoding, rendering and export are fast enough for the specs.
The first build compiles every dependency once into `target/e2e/` (about 5 minutes on the dev PC);
later builds only rebuild what changed.

**Own output folders**, so a test build never replaces a normal one: `pnpm dev` keeps using
`target/debug/`, `pnpm build` / `tauri build` `target/release/` and `ui/dist/`. The e2e UI build is
never embedded into a normal binary, and the e2e binary is never `target/debug/cutframe.exe`.

`FFMPEG_DIR`, `FFMPEG_INCLUDE_DIR` and `FFMPEG_LIBS_DIR` default to the provisioned `.ffmpeg/`
(`pnpm setup:ffmpeg`) when the shell does not set them.

### How the app is started

`e2e/src/app.ts` starts `target/e2e/debug/cutframe.exe` with

- `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222`: WebView2's DevTools
  protocol (CDP). Chromium binds it to `127.0.0.1` only (checked with `netstat`: `127.0.0.1:9222
  LISTENING`). Nothing in the app sets this variable; only these scripts do, so a normal or release
  build never opens a debugging port.
  `CUTFRAME_E2E_CDP_PORT=<port>` picks another port: Windows sometimes reserves a range around 9222
  for Hyper-V/WSL (`netsh int ipv4 show excludedportrange protocol=tcp`, e.g. 9174-9273), and
  WebView2 then opens no endpoint at all (`no CDP endpoint ... within 60000 ms`).
  An elevated app (run as administrator) opens none either: since version 150 the WebView2 Runtime
  ignores the `WEBVIEW2_*` variables there, so run the suite from a normal terminal. The CI runner is
  elevated, so `ci.yml` sets the port through the machine policy `AdditionalBrowserArguments`.
  When no endpoint opens, the error lists the WebView2 command line, the reserved ports and the end
  of the app log.
- `CUTFRAME_DATA_DIR=<fresh temp folder>`: preferences, recent list, autosave, window state, the
  WebView2 profile (`localStorage`) and logs all go there, never to the user's
  `%APPDATA%\app.cutframe.editor`. Only the e2e build honours it. Because the profile is separate,
  the CDP port works even while the user's own Cutframe is open, and single instance is off.
- `CUTFRAME_E2E_SYNTHETIC_INPUT=1`: the voiceover recorder offers one input, id `synthetic`, that
  records a steady tone instead of the PC's microphones (`src-tauri/src/recorder.rs`; only the e2e
  build honours it). Recording specs work on a machine without a microphone and never record the
  room; `pnpm e2e:app` gets the same input.
- `CUTFRAME_E2E_FAKE_VOICE=1`: text to speech offers one voice, `Test voice`, that speaks a tone
  (`src-tauri/src/tts.rs`), so it works without installed voices.
- `CUTFRAME_E2E_SUBTITLES=<data folder>/import-subtitles.ass`: while that file exists, *Import
  subtitles* reads it instead of opening its native dialog (`src-tauri/src/e2e.rs`). A spec writes it
  just before the import and deletes it after (`subtitlesFile` in `app.ts`).
- `CUTFRAME_E2E_CUTOUT_MODELS=<folder>` (set by hand): cutouts use the real `modnet.onnx` and
  `slimsam-*.onnx` from that folder instead of made-up models. Then only the test with real footage in
  `37-cutout` runs: `$env:CUTFRAME_E2E_CUTOUT_MODELS="D:\cutframe-testmedia\models-0930"; pnpm e2e 37-cutout`.
  It needs `people\talking-1080p-ccbysa.webm` in `CUTFRAME_TEST_MEDIA` and takes two minutes.
- `CUTFRAME_E2E_REAL_UPSCALE=1` (set by hand): upscaling uses the real model, and needs a hardware GPU
  (`src-tauri/src/upscale.rs`). For manual checks with `pnpm e2e:app`.
- `CUTFRAME_E2E_MCP_EXE=<cutframe-mcp.exe>` (set by hand): `36-mcp-edit` talks to the app through this
  server, such as the one unpacked from a `.mcpb` bundle, instead of `cutframe --mcp`.

It is stopped by pid with `taskkill /PID <pid> /T /F` (the app and its WebView2 processes), never by
image name, so another Cutframe the user has open is not touched.

## 2. Running the suite: `pnpm e2e`

```bash
pnpm e2e                                # build, then run every spec
pnpm e2e --no-build                     # reuse the last e2e build
pnpm e2e --no-build -- specs/04         # Playwright arguments after `--` (a file, -g "<title>", --headed is meaningless here)
```

The Playwright global setup (`e2e/src/global-setup.ts`) starts the app once with a new temp
`CUTFRAME_DATA_DIR`, waits for the CDP endpoint, checks that `chromium.connectOverCDP` finds the
Cutframe page with `window.__cutframeE2E`, and records the pid in `e2e/results/app.json`. Each
worker attaches over CDP (`e2e/src/fixtures.ts`); specs run one at a time (one app, `workers: 1`). After a failed test Playwright starts a new worker, which cannot always attach to the WebView2 again ("Browser context management is not supported"); the fixture then restarts the app with the same data folder, so one failure does not fail every spec after it.
The returned teardown stops the app's process tree, also when specs failed, copies the app logs to
`e2e/results/app-logs/` and deletes the temp folder. `run.ts` stops a leftover app after Playwright
exits, and the next global setup stops one a killed run left behind.

Not part of `pnpm check`: it needs a built app and takes minutes. Run it after changes to
user-facing flows and before a release tag (CLAUDE.md quality gates). It takes about 35 s plus the
build on the dev PC.

### Results

| Path in `e2e/results/` | What |
|---|---|
| `html/index.html` | Playwright HTML report (attachments, annotations such as the ffprobe streams) |
| `report.json` | machine-readable results |
| `screenshots/<test>.png` | webview screenshot after every test; the native preview shows as an empty (black) area there |
| `preview/<name>.png` | preview readbacks (below) |
| `artifacts/` | per-test output, `error-context.md` (accessibility snapshot) on failure |
| `app-logs/` | the app's log files of the run |

### Helpers for specs (`e2e/src/`)

| Module | Use |
|---|---|
| `fixtures.ts` | `test`/`expect`; `page` is the app's page; `app.restart(quitApp)` quits (File → Exit) and starts the app again with the same data folder; `workDir()` is the run's scratch folder (projects, exports, copied fixtures) |
| `ui.ts` | `newProject`, `goHome`, `menu(page, "file", "save")`, `queueDialogs`, `importMedia`, `appendToTimeline`, `clickClip`, `drag`, `clickRuler`, `snapshot`, `waitForSnapshot`, `playhead`, `copyFixture`, `quitApp` |
| `preview.ts` | `readPreview(page, w, h)` fetches `http://media.localhost/preview/frame?w=&h=` from the page (retries while `503`; the first answer may come before the decoder has delivered a new clip's frame and be black), `readDrawnPreview(page, drawn?)` reads until `drawn` holds (default: anything lit), for the first read after adding a clip, `settledPreview` waits until two reads show the same picture (after a seek or a source change), `savePreview` writes a PNG and attaches it, `compareFrames`/`expectFramesMatch` use the tolerance of `crates/engine/tests/golden.rs` (max channel difference 2, at most 0.1 % of pixels off by more than 1), `psnr` and `worstBlockDifference` compare lossy copies, `litShare`, `meanColor`, `meanLitColor` |
| `mcp.ts` | `McpClient` (an AI client over `cutframe --mcp`: `call`, `refusal`, `frame`) and `editThroughMcp`, the scripted edit |
| `ffprobe.ts` | `ffprobe(file)` with `.ffmpeg/bin/ffprobe.exe` (JSON streams and format) |
| `paths.ts` | `fixture(name)`: `crates/engine/tests/fixtures/media/` (generated, licence-clean media) |

Rules for specs: drive the UI through `data-testid`s; queue dialog answers **before** the action
that opens the dialog (an empty queue opens the real native dialog); read state through
`__cutframeE2E.snapshot()`; never put model logic in TypeScript and never change the project except
through the UI or an existing tauri-specta command. Dialogs that Rust opens (fonts, subtitle
import/export) are not covered by the queue; for the subtitle import use `CUTFRAME_E2E_SUBTITLES` (above).

### Real test media: `CUTFRAME_TEST_MEDIA`

Specs that need real phone footage read the folder from `CUTFRAME_TEST_MEDIA` (design §5, "Real test
media"; outside the repository) and call `test.skip` with a reason when it is not set. Today that is
`02-import-relink.spec.ts` › "real phone footage from CUTFRAME_TEST_MEDIA imports", `13-stickers-shapes`, `17-face-blur`,
`18-object-tracking`, `20-groups-compounds-curves`, `22-speech-tools` and the 4K tests of `21-performance`. Set it once
for the user (PowerShell): `[Environment]::SetEnvironmentVariable('CUTFRAME_TEST_MEDIA', 'D:\cutframe-testmedia', 'User')`.

### Scenarios

| Spec | Design §5 scenario | Checks |
|---|---|---|
| `01-project-lifecycle` | 1 | home screen; new project, import + append, Save through the dialog queue, back home, reopen from the recent card: same project id, clips and media |
| `02-import-relink` | 2 | five fixtures (H.264, HEVC HLG + Dolby Vision box, portrait VFR HEVC, PNG, WAV) import with kind/HDR, posters load; a renamed file shows the missing notice after reopening and is relinked through Locate; real media (skips without `CUTFRAME_TEST_MEDIA`) |
| `03-timeline-editing` | 3 | append twice, select, magnetic off, move by drag, trim by the edge, split at the playhead, delete, undo/redo, undo back to the start; all checked in the snapshot |
| `04-transform-preview` | 4 | inspector scale 50 % and position X; preview readback shows the smaller, then moved picture; undo gives back the original frame within the golden tolerance |
| `05-text-title` | 5 | add a title, type in the docked editor, bold, double size, red fill; each step visible in the readback |
| `06-playback` | 6 | Space plays, the playhead advances in real time, Space pauses and the playhead stays |
| `07-export` | 7 | 2-second timeline exported at 1080p H.264 into the work folder; ffprobe: 1920x1080 H.264 at 30 fps, stereo AAC, duration 2 s |
| `08-preferences-locale` | 8 | language Polish, File → Exit, restart: Polish; English, restart: English; back to System |
| `14-text-advanced` | task 0590 | a title; Ctrl+B and a red colour on one word in the docked editor, undo/redo; a Library style; curve 40 %; an own style saved and deleted; the typewriter reveal from the Library; every template once; save, reopen (spans, curve, animations kept); 1080p H.264 export |
| `09-filters-adjust` | task 0540 | the Mono classic filter from the inspector makes the readback grey; exposure typed into the Adjust tab is stored; the compare toggle shows colour left of the divider and grey right of it; "Add adjustment layer" puts a neutral `adjust` clip on a new adjustment track |
| `10-transitions` | task 0550 | a click next to the cut selects it; the cross dissolve from the inspector's package grid goes on the left clip; a typed 1 s duration is stored as one history entry; undo restores the duration, then removes the transition |
| `11-compositing` | task 0560 | the circle mask from the inspector darkens the top edge and keeps the centre; "None" removes it |
| `12-effects` | task 0570 | "Add effect" puts a white `border` on the clip (the readback corner turns white); a second effect moves above it; the eye turns the border off; remove takes it away |
| `13-stickers-shapes` | task 0600 | *Add sticker* places the generated animated GIF and WebP at the playhead as looping clips; a stretched sticker repeats every loop and survives save/reload; each shape kind from the timeline menu renders, the stroke toggle and a typed width edit the rectangle and undo/redo both; a 720p H.264 export holds the shapes (skips without `CUTFRAME_TEST_MEDIA`) |
| `19-voiceover` | task 0610 (F2.78) | Insert → Record voiceover (toolbar button) opens the panel on the synthetic input, the input meter moves; with the countdown off a 1.5 s take lands on a new audio track; a discarded take adds nothing; closing the panel shows the inspector again; Ctrl+Z removes the take in one step |
| `20-groups-compounds-curves` | task 0640 (F2.90, F2.91, F2.95) | a title and a clip grouped with Ctrl+G move together and ungroup; the hero curve changes the length, one undo takes it back; Alt+G combines two clips, a double-click opens the compound, a trim inside shortens it outside, undo from outside opens it again, Alt+Shift+G takes it apart; a retimed compound says why it is not uncombined; saving, reopening and exporting with a compound open cover the whole project; phone footage looks the same combined and exports with a curve on the compound (skips without `CUTFRAME_TEST_MEDIA`) |
| `21-performance` | task 0700 | the cache preferences validate the limit and are kept; a proxy made by hand is cancelled from the job list (playback holds it there), made, removed, and Clear cache works while the preview uses it, all without an undo step or unsaved changes; 4K HEVC gets a proxy by itself (job, "P" mark, "Proxy" badge), *Use proxies* switches it off and on, both pictures match; a 4K export with a proxy active equals one without it far closer than a trip through 1080p would (both 4K tests skip without `CUTFRAME_TEST_MEDIA`); a stack of blurs is marked heavy, *Render preview* makes it ready, an edit undoes that, undo finds the same file again, playback runs through it, *Delete rendered preview* removes it; automatic rendering |
| `22-speech-tools` | task 0720 (F3.09-F3.12) | the phone clip with its sound muted for one second in three: three pauses found, a longer minimum hides them, one unchecked, two cut, one undo brings them and the review back; an imported ASS karaoke file as a transcript: a word cut from video and caption, the Polish hesitation found and cut, each undone in one step; a title read aloud by the fake voice onto a new audio track (skips without `CUTFRAME_TEST_MEDIA`) |
| `23-pro-audio` | task 0730 (F3.13-F3.24) | on a generated tone over hiss: noise learned at 50 % and undone in one step, a robot voice at 30 %; the mixer pans and ducks a track; the timeline normalised to -23 LUFS through the master volume and undone |
| `24-beats` | task 0740 (F3.20, F3.21) | a made-up 120 BPM track: beats detected at about 120 BPM, three clips shortened so that each ends within one frame of a beat, both edits undone in one step each |
| `25-curves-hsl` | task 0760 (F3.25, F3.26) | greens drained with an HSL slider and the red curve's black point dragged up, both seen in the preview readback; the drag undone and redone in one step; the curve reset |
| `26-choose-faces` | task 0775 (F3.39) | "Find faces" on a photo of three people lists three and blurs none; one ticked by its box on the preview; "Blur selected" changes only that face in the preview readback; one undo |
| `27-versions-archive` | task 0800 (F3.59, F3.60) | a version kept under a name brings a deleted clip back, undone in one step, and the replaced state is kept too; a collected project opens with its media after the original file was deleted |
| `28-scene-cuts` | task 0770 (F3.41) | the committed three-scene clip split at 1 s and 2 s by the background job, joined again by one undo |
| `29-stabilization` | task 0770 (F3.34) | the committed shaky pattern: *Strong* makes the pictures at 1 s, 1.5 s and 2 s clearly more alike, *Light* and *Off* are plain edits, *Off* gives the pictures from before |
| `30-auto-reframe` | task 0770 (F3.40) | the panned face clip in a 9:16 canvas: fills it, position keys keep the head in view, one undo step |
| `31-frame-effects` | task 0780 (F3.35-F3.37, F3.42) | the moving disc at half speed: *Blend* and *Smooth* each change the picture between two source frames, so do motion blur and noise reduction, and everything off gives the picture from before |
| `32-audio-sync` | task 0810 (F3.58) | a made-up recorder that ran 4 s before a film with the same, quieter sound: *Sync by audio* from the Clip menu cuts those 4 s within one frame, the film stays, one undo |
| `33-object-removal` | task 0940 (F4.03) | the panned portrait on a plain background: tracked, removed (its place looks like the background, its pixels are not in the media panel), shown again, two undo steps give the pictures from before |
| `34-enhance-cover` | task 0950 (F4.04, F4.21) | the panned portrait: *Auto enhance* changes the picture and one undo brings it back; the export dialog suggests three frames with pictures and the clicked one becomes the cover |
| `35-content-search` | task 0960 (F4.22) | *Content* beside the media search offers the model download with its size and downloads nothing by itself; the search by name is as before after switching back |
| `36-mcp-edit` | task 0920 | `cutframe --mcp` (`e2e/src/mcp.ts`) makes a whole video over stdio from the home screen: two films, cut, dissolve, keyframed zoom, in/out animations, mute, shape, title, adjustment layer, SRT in and out, save, 720p export (ffprobe), reopen; every edit shows in the editor and is one undo step; refusals for used media, existing files and unsaved work; real footage with `CUTFRAME_TEST_MEDIA`, else fixtures. Task 1006: styled titles, a template, an own style from the editor, karaoke captions restyled in one step, their pixels in the frame and in the export. Task 1007: clips cut within a frame of the beats, noise reduction, voice, ducking, -14 LUFS measured again |
| `37-cutout` | task 0930 (F4.01, F4.02) | with made-up models: *Remove background* leaves the canvas around the middle of the picture, one undo and redo, *Person outline* on the same cutout; a tracked object cut out, a *Keep* stroke, the export refused until *Prepare cutouts*, the stroke undone in one step |
| `38-auto-highlights-edit` | task 0970 (F4.12, F4.13) | highlights of a made-up minute avoid its silent and its black stretch, *Play* stops at the end of one, two are added upright in one undo step, *Export…* opens the dialog with the in/out range; a video with scene cuts and a photo cut to 120 BPM drums, within a frame of the beats and of the plan, one undo step; both on real footage with `CUTFRAME_TEST_MEDIA` |
| `39-upscale` | task 0980 (F4.05) | with a made-up model: *Upscale…* in the clip menu, the job, a picture that differs from the original; *Compare* shows the original on its left half; the eye, undo and redo give the exact pictures from before; *Remove* and its undo; the exported frame is closer to the enhanced picture than to the original |
| `40-face-retouch` | task 1040 (F4.07, F4.08) | a drawn face with the real face model: a makeup preset changes the lips and not the wall, undo gives the picture from before, a second effect needs no new search, an export; the box of *Body shape* is dragged on the preview |

## 3. Interactive testing with Playwright MCP: `pnpm e2e:app`

```bash
pnpm e2e:app                 # build, start with CDP on 127.0.0.1:9222 and a fresh temp data folder
pnpm e2e:app --no-build      # reuse the last e2e build
pnpm e2e:app --port=9333     # another port
pnpm e2e:app --stop          # from another shell: stop the app a running `pnpm e2e:app` started
```

It prints the pid, the CDP endpoint and the data folder, and keeps running until Ctrl+C, the app
window is closed or `pnpm e2e:app --stop` (the pid is kept in `e2e/results/e2e-app.json`). An agent
starts it as a background command. The data folder stays after the stop (its `logs/` may help).

Register Playwright MCP **locally** (user scope, not committed to the repository) once:

```bash
claude mcp add --scope user playwright-cutframe -- npx -y @playwright/mcp@0.0.86 --cdp-endpoint http://127.0.0.1:9222
```

Playwright MCP then attaches to the running app instead of launching a browser: accessibility
snapshots, clicks and typing on the real UI, console and network logs, and `browser_evaluate` for
`window.__cutframeE2E` (dialog queue, snapshot, timeline geometry). Start `pnpm e2e:app` before the
MCP tools are used; restart the MCP server (or the session) if the app was restarted. Findings worth
keeping become specs in `e2e/specs/`.

### Verified steps (2026-12-03, dev PC)

The same steps as the MCP tools, done with a plain Playwright script over CDP:

1. `pnpm e2e:app --no-build` in the background; it printed pid, `http://127.0.0.1:9222` and the
   data folder; `netstat -ano` showed `127.0.0.1:9222 LISTENING` only.
2. `chromium.connectOverCDP("http://127.0.0.1:9222")`, page `http://tauri.localhost/` found in the
   default context, `window.__cutframeE2E.version === 1`.
3. Click `home-new-project`; `__cutframeE2E.dialogs.push({ kind: "open", value: ["…\\h264-aac.mp4"] })`;
   click `media-import`; no native dialog opened.
4. `__cutframeE2E.snapshot().project.media` → `h264-aac.mp4`, `video`, `online`, duration
   705600000 flicks (1 s); the accessibility snapshot of `media-bin` listed the item; screenshot
   taken.
5. `browser.close()` only disconnected (the CDP endpoint still answered); `pnpm e2e:app --stop`
   stopped the app's process tree and the port closed.

With MCP the same is: `browser_click` on the New project button, `browser_evaluate` with the
`dialogs.push` call, `browser_click` on Import, `browser_evaluate` of `__cutframeE2E.snapshot()`,
`browser_snapshot`.

## 4. Computer-use checklist (presentation)

The preview is a native child window over WebView2 (ADR-0005), so a webview screenshot shows an
empty area there, and the preview readback checks the render graph, not how the frame reaches the
screen. These checks need the real screen: Claude with computer use through the Claude desktop app
on the PC, on demand (before a release that touches the preview or playback), not on every change.
Start the app with `pnpm e2e:app` (isolated data) or `pnpm dev`, and use media from
`CUTFRAME_TEST_MEDIA` (the iPhone HDR clip, a 4K60 clip, a portrait clip).

| # | Check | Pass when |
|---|---|---|
| 1 | Preview z-order and alignment | with a clip on the timeline, the preview image sits exactly inside the preview area (no offset, no gap, no overlap with the panels, toolbar or timeline); stays aligned after resizing the window, dragging the panel splitters, maximising and restoring, collapsing the media bin and inspector, and moving the window between two monitors (if present) |
| 2 | Hide for overlays (ADR-0005 §4) | every overlay that covers the preview area hides the native preview while open and shows it again on close: main menus (File, Edit, Clip, Insert, AI, View, Help) and their submenus, the export dialog, preferences, the shortcut reference (`?`), the unsaved-changes prompt, a context menu over the preview, a dropdown (preview zoom / quality) and a toast over it; no flicker of the preview over an overlay |
| 3 | HDR look | the iPhone HLG / Dolby Vision clip and (if available) an HDR10 PQ clip look like the phone's SDR rendering: no washed-out greys, no clipped highlights, natural skin tones, same look in the preview and in a short H.264 export played in the Windows player |
| 4 | Playback smoothness | a 4K60 HEVC clip and a 1080p clip play from the timeline for 20 s with sound in sync (clap or speech), no visible stutter, `dropped-frames` stays near 0 on the dev PC's GPU; play/pause with Space responds at once; full screen (F) plays smoothly too |
| 5 | Portrait and rotated media | the portrait 9:16 clip shows upright in a 9:16 project and pillarboxed in a 16:9 project |
| 6 | Real-mouse preview input (ADR-0005 amendment 2026-12-15; CDP bypasses this path) | with the OS mouse, not CDP: a click on a picture selects its clip; dragging it moves it (one undo step) and keeps going when the pointer leaves the preview; a corner drag scales; the cursor changes over a layer, a corner and the rotation handle; the chroma key eyedropper picks a colour on click; Ctrl+wheel zooms and a drag pans while zoomed; a double-click on a text clip starts editing; after a press on the preview, Escape and Space still work (focus stays in the webview) |

### Results

Fill in a row per run (date, who: owner or an agent with computer use, build, result per check
1–6, notes; check 6 was added on 2026-12-15, earlier rows have no result for it).

| Date | By | Build | 1 | 2 | 3 | 4 | 5 | Notes |
|---|---|---|---|---|---|---|---|---|
| 2026-12-10 | Claude (computer use + CDP) | e2e build of `a2ac34b` (0.7.5), RTX 3070 Ti, one monitor at 125 % | pass | pass | partly | pass, see notes | pass | see the notes below the table |

Notes for the 2026-12-10 run (media from `D:\cutframe-testmedia`, the synthetic set of
`scripts/generate-testmedia.ps1`):

1. The `CutframePreview` child window matched the DOM preview area to 1 px (the area minus the
   transport row) at the default size, maximised, restored, at 1200×800, after dragging the
   preview/timeline and media-bin/preview splitters and with the media bin and inspector hidden.
   Only one monitor, so moving between monitors was not checked. Finding: at about 1190 CSS px
   window width (the minimum is 1100) the preview transport row overflows: horizontal scrollbars
   appear under the media bin and the preview, and the full-screen button is cut off.
2. File, Edit, View and Help menus, the export dialog, project settings, preferences (Ctrl+,), the
   shortcut reference (`?`), the unsaved-changes prompt and the zoom dropdown each hid the preview
   while open and showed it again on close. There is no context menu over the preview, and the
   toast (Help → check for updates) opens bottom right over the timeline, not over the preview.
   Flicker cannot be judged from still screenshots.
3. Synthetic colour bars only, so skin tones were not checked and no phone SDR rendering exists to
   compare with. HLG / Dolby Vision clip: the preview readback and a frame of a 1080p H.264
   export (decoded with the pinned FFmpeg instead of the Windows player) match, with no washed-out
   greys. HDR10 PQ clip: the saturated yellow bar turns orange in the preview (255, 177, 0); the
   bars are full BT.2020 primaries, so this may be gamut clipping rather than a tone-mapping bug.
   Check again with real phone footage.
4. 4K60 HEVC clip in a 30 fps project: 20 s in real time, `dropped-frames` 5. 1080p H.264
   clip: 0 dropped. After Space, the playhead moved about 0.4 s later (1080p) and about 0.9 s later
   (4K60), measured over CDP, sampling overhead included. Full screen (F) plays, and the clip's
   burnt-in timecode follows the UI timecode. Audio sync was not checked, because the agent cannot
   hear the sound. Once, after pausing in full screen and pressing Escape, the webview stayed black
   for about 1 s, with the preview at a stale position. This did not happen again.
5. The portrait clip (display matrix −90°) is upright, the same as FFmpeg's autorotate. It is
   pillarboxed in a 16:9 project and fills the frame in a 1080×1920 project.

## 5. CI

`ci.yml` is manual only. `gh workflow run ci.yml -f e2e=true` runs `pnpm e2e` in the Windows
`windows-installer` job (with `-f package=true` too, after the installer build, the smoke test and
the installer checks) and uploads `e2e/results/` as the `cutframe-e2e-results` artifact. The runner has no GPU, so the app renders on WARP like the
smoke test; specs that need `CUTFRAME_TEST_MEDIA` skip. The e2e package's type check
(`pnpm --dir e2e typecheck`) is part of `pnpm check` and of both checks jobs.
