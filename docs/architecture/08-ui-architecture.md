# 08 — UI architecture

> **Audience:** `frontend`, with `backend` for the generated contract. How the React app is put
> together: screens, layout, stores, the sync layer to Rust, the one action registry behind menus and
> shortcuts, and the canvas timeline.

---

## 1. Boot and the two screens

```
ui/src/main.tsx      React root, StrictMode
ui/src/App.tsx       providers, the two views, the global dialogs
```

`App` starts these things (and the feature syncs named below) once and then renders a view:

| Start | What it does |
|---|---|
| `startJobSync()` | listens to `job-progress`, `media-job-report`, `job-finished`; feeds the import store and `jobResults` |
| `startJobListSync()` | subscribes to `jobs-changed` and `job-progress`, then fetches `listJobs`; feeds `jobStore` |
| `startProxySync()` | subscribes to `proxy-states-changed` and `proxy-layers-changed`, then fetches `getProxyStates`; feeds `proxyStore` |
| `startRenderCacheSync()` | subscribes to `render-cache-changed`, then fetches `getRenderCache` (dropped if an event came first); feeds `renderCacheStore` |
| `startProjectSync()` | subscribes to `project-changed`, `quit-requested`, `open-file-requested`, `app-info-changed`, cancels a stale gesture, fetches the first state, opens the launch path, then offers recovery |
| `installShortcuts()` | one `keydown` listener that resolves the action registry |
| `loadPreferences()` | fetches preferences, stores them and applies the UI language |

```mermaid
flowchart LR
  boot["main.tsx"] --> app["App"]
  app -->|"view === editor"| editor["EditorLayout (TopBar, panels, StatusBar)"]
  app -->|"view === home"| home["HomeScreen (recent projects)"]
  app --> dialogs["ProjectSettings, Preferences, Shortcuts, Recovery, UnsavedChanges, About, ErrorDialog"]
  app --> toaster["Toaster (toastStore)"]
```

- **Home is a view, not a document.** The Rust model always holds one project; Home shows the recent
  list of an empty untitled project. Opening or creating a project switches `view` to `editor`.
- `started` in `uiStore` is `false` until the launch path has been handled, so a project
  double-clicked in Explorer opens the editor without the home screen flashing first.
- Home **unmounts** the editor, and with it `PreviewArea`, which hides the native preview.

## 2. Editor layout

`EditorLayout` (`ui/src/features/editor/EditorLayout.tsx`) is three rows: `TopBar`, the panel groups,
`StatusBar`.

```
┌ TopBar: logo, project name, menus, undo/redo, export progress, jobs, Export ───┐
│ ┌ LeftPanel ┐ ┌──────── PreviewArea ────────┐ ┌ Inspector ─┐                 │
│ │Media|Capt.│ │                             │ │            │                 │
│ │           │ │                             │ │ + History  │                 │
│ └───────────┘ └─────────────────────────────┘ └────────────┘                 │
├ Timeline (toolbar, markers panel, track headers, canvas, master strip) ───────┤
└ StatusBar: GPU, preview mode, GPU notice, auto captions progress, version ───┘
```

- **Theme ("Kosmos, calm", task 1340).** Colours, radii and fonts are tokens in
  `ui/src/index.css` (oklch; dark only). The editor root and the home screen use `app-ground` (a
  still radial navy gradient plus a cyan horizon glow); `features/editor/Backdrop.tsx` draws a
  sacred-geometry SVG and eight bokeh dots behind the panels (`aria-hidden`, no pointer input).
  The figure turns once per 240 s only while `playheadStore.state === "playing"` (CSS
  `animation-play-state`, re-rendered only on start/stop) and never under
  `prefers-reduced-motion`. Panels are floating cards (`panel-card`: 14px radius, 1px `--border`,
  soft shadow) with 8px padding and 8px gaps in which the resize handles live (invisible at rest,
  a `--border` line on hover/drag). Panels are 84% opaque `--panel` / 86% `--timeline`, with no
  `backdrop-filter` (WebView2 repaint cost); sticky headers use `--panel-solid`. Accents: muted
  gold `--primary` (selection, focus ring, active tab via `active-soft`) and muted cyan `--cyan`
  (toggles via `toggle-on`, filter pills, the saved and GPU dots, the timeline zoom slider). Only
  three things glow: Export and Play (`hero`, a gold→pink gradient) and the playhead. The timeline
  renderer reads per-kind `--clip-<kind>`, `--clip-<kind>-border` and `--clip-<kind>-label`, draws
  the selected clip as a 1.5px gold frame with `--clip-selected-glow`, and the playhead as a
  gold→cyan (`--playhead` → `--playhead-end`) line with a triangle cap and fading "root" curves
  at its foot; the canvas is cleared each frame so the translucent timeline panel shows through. The
  preview picture box is inset from the panel edge and its frame is a box-shadow, so the native
  slot keeps the box's exact rect; `--preview-bg` stays near black. Fonts: Geist Variable (UI,
  canvas labels) and Geist Mono Variable (`font-mono`: timecodes), bundled via
  `@fontsource-variable/*`. Text on panels keeps at least 4.5:1 (`--muted-foreground` #9aa7d0,
  `--muted-foreground-min` #8c9ac4).
- **Themes.** Kosmos is the default; *Classic (violet)*, the look from before task 1340, is the other
  choice in Preferences → General. `stores/themeStore.ts` keeps it in `localStorage` (`ui.theme.v1`;
  no meaning in Rust), puts `data-theme` on `<html>` before the first render and switches at once,
  without Save. Classic is a second set of the same tokens (`:root[data-theme="classic"]`) plus a few
  overrides inside the utilities: flat panels edge to edge with 1px lines, no gradients or glows,
  Inter, no backdrop, a plain playhead (`--playhead-shape: plain`) and the violet logo
  (`components/Logo.tsx`). The timeline canvas reads its tokens again when the theme changes. A new
  colour token needs a value in both sets. The app icon is the same in both.

- **Voiceover** (F2.78, `features/voiceover/`, design `audio-basics.md` §6.4): Insert → Record
  voiceover… (also the timeline toolbar microphone, a toggle) sets `uiStore.voiceoverOpen`, and
  `VoiceoverPanel` replaces the inspector (and the history panel) in the right column.
  `voiceoverStore.ts` is the controller: `listAudioInputs`, then `openRecorder` with the remembered
  `recordingInput` (the default device when it is gone) and `recordingChannel`; Record runs the
  UI-only 3 s countdown (`recordingCountdown`), then `startRecording(recordingTimelineSound,
  recordingPlayTimeline)`. **Play the timeline while recording** (`recordingPlayTimeline`, design
  `audio-polish.md` §6.5) off records at the playhead over a paused timeline; **Play timeline
  sound** is then disabled. Stop waits for the `stopRecording` job (the take lands on a new
  "Voiceover N" track, one undo step); while it runs, `applyStopProgress` (fed by `job-progress`)
  turns "Adding the take…" into "Aligning the voiceover… N%" during the drift correction stage
  `aligningTake`.
  Discard calls `discardRecording`; closing the panel or leaving the editor calls `closeRecorder`.
  The states are the pure reducer `recorderMachine.ts` (`closed → opening → monitoring → countdown
  → starting → recording → finishing → monitoring`, plus `failed` for no device, a blocked
  microphone, an open error or a lost device). `recorder-status` (`startVoiceoverSync` in `App`)
  feeds the input meter (`meters`, key `recorder:input`), the take's length (written straight to
  the DOM), problems and the "No signal" hint after 3 s of zero peaks (platform text). From the
  countdown to the end of a take `uiStore.recording` is set: `isEnabled` turns every action
  (menus, shortcuts, toolbar) off, the top bar, media panel and timeline are `inert`, and a
  capture-phase key handler makes Space / Escape stop (Escape cancels the countdown); R records
  while focus is in the panel. Device, channel and the three toggles persist in the preferences;
  the latency correction is Preferences → Audio (ms, −200…500).
- The left panel (`LeftPanel.tsx`) has four tabs, *Media* (`MediaBin`), *Library* (`LibraryPanel`), *Captions*
  (`CaptionsPanel`) and *Auto* (`AutoPanel`), switched by `uiStore.leftTab`; all stay mounted in `<Activity>`, so the
  hidden ones keep their search and scroll. The tab switch replaces each panel's title (`tabs` prop).

- Panels are `react-resizable-panels`: two groups (rows and columns), media bin and inspector
  collapsible. Sizes live in `localStorage` under `layout.editor.v1.rows` / `.columns` through a
  **safe** storage wrapper: blocked storage or a damaged entry falls back to the default layout
  instead of throwing (`layout.ts`).
- Dragging a panel below its minimum collapses it; `EditorLayout` mirrors that in
  `uiStore.collapsedPanels` for the View menu's check marks.
- View → Reset panel layout removes every saved layout and bumps `layoutVersion`, which remounts the
  groups with default sizes.
- The timeline canvas draws project markers on the ruler and clip markers on the clip bodies; the
  toolbar Flag (View → Markers panel) mounts `MarkersPanel` above the tracks for the project and the
  selected clip. Track height, thumbnail size and the ripple-trim toggle are `uiStore` preferences
  persisted in `localStorage`; the in/out range is `timelineViewStore` state, drawn as a shaded
  outside region with ruler handles (`timeline-productivity.md`).
- `StatusBar` sits **below** the timeline, so no tooltip from it can reach the native preview. It
  shows the adapter and backend, `previewMode`, a warning for a software adapter, a dismissible
  runtime GPU notice and the version. Failed commands are toasts (§9), not a status-bar line.
- The jobs button in `TopBar` (`features/jobs/JobsMenu.tsx`, design `performance.md` §7) shows the
  number of unfinished background jobs; its popover has a row per job with stage, subject, percent
  or *Waiting* / *Paused*, and Cancel. The button selects only the count and each row only its own
  job in whole percents, so 10 Hz progress never re-renders `TopBar`.
- Proxies (task 0700, design `performance.md` §7): the preview quality menu has *Use proxies* (the
  `useProxies` preference, saved at once) and the transport bar shows a "Proxy" badge while
  `proxyStore.layers` is not 0. The media panel marks items with a ready proxy with "P"; its context
  menu makes and removes proxies of the selected items that allow it (`proxyActions.ts`). Only jobs
  started there report a failure as a toast; automatic ones fail quietly. The size limit and the two
  automatic options are form fields of Preferences → Cache, sent by Save.
- Render cache (task 0700, design `performance.md` §7): a 3 px strip at the bottom of the timeline
  ruler marks the heavy parts: orange not rendered, blue being rendered, green ready; at 40 % opacity
  after an edit until Rust has looked at the timeline again. Hovering a part on the ruler says the
  same in words (the canvas's `title`, set without React). *Render preview* and *Delete rendered
  preview* are in the right-click menu of an empty lane (`cacheActions.ts`); only a job started there
  reports a failure as a toast.
- The main menu (`MENUS` in `features/editor/actions.ts`) is File, Edit, Clip, Insert, AI, View and
  Help. An entry is an action or a submenu of actions (moving clips, keyframes, compound clip,
  shape), which keeps each menu short enough for a small screen. The AI menu has the connector's
  switch (`mcpStore.ts`), *Connect Claude, ChatGPT, Gemini, Grok…* (Preferences on the AI connector tab, with one
  button per program in `AiClients.tsx`) and the
  functions that run on this computer; those for clips follow the rules of the clip menu
  (`aiActions.ts`).
- `TopBar` shows the project name, the main menu and undo/redo buttons built from the action
  registry. Export (File → Export…, Ctrl+E; enabled whenever the timeline has content) opens
  `ExportDialog` (`features/export/`): a *Video / Audio only / Current frame* choice (task 0400)
  at the top, then per target the presets and the collapsed custom section (video), the format
  (WAV / MP3 / AAC `.m4a`) or the format and the playhead's timecode (PNG / JPEG; the playhead
  when the dialog opened is the still's `time`), a *Range* row for video and audio (*Whole
  timeline* / *Custom* with start and end timecode fields and *Set from playhead*;
  `TimecodeField` parses with `parseTimecode` in `lib/time.ts` on the project rate and sends
  `range`, which Rust validates as `invalidRange` and clamps), a *Cover* row for video (*None* /
  *Frame* at a timecode / *Image* from the dialog plugin's file picker; sent as `cover`, Rust
  reports `coverMissing` and `coverFailed`; with *Frame*, *Suggest frames* (task 0950,
  `CoverSuggestions.tsx`, `coverSearch.ts`) offers three pictures of the range; a hint points to the frame export for YouTube
  thumbnails). The preset select lists the built-in presets (YouTube 1080p, 4K, Shorts, Square;
  Square is the default for a 1:1 canvas), then the user's saved presets (`userPresets.ts`:
  `{ id, name, choice, customMbps }` records in `localStorage` `export.userPresets.v1`, parsed
  defensively, records with unknown enum keys dropped; *Save as preset…* replaces a same name
  after asking, *Delete preset* for a selected saved one), then Custom. Range and cover reset each
  time the dialog opens; saved presets persist. Name and folder with the target's extension
  shown (`settings.ts`: added unless the name ends in it; switching the target swaps a typed old
  extension), a debounced `checkExport` summary per target (`summary.ts`; a still shows Rust's
  `stillTime` and never the size estimate) with issues, overwrite confirmation; the native preview
  is hidden while it is open. While a video or audio export runs the dialog opens on *Current
  frame*, and video and audio show "an export is running" with Export disabled: they share the
  export slot, a still does not. `useExportStore` (fed by `startExportSync` from `jobProgress`,
  `exportReport`, `jobFinished` and `exportCapabilitiesChanged`) routes every event by job id:
  `job` is the one video or audio export and drives the progress card in the top bar (stage,
  percent, ETA computed in the UI, Cancel); `stills` are the still jobs (`startExportJob` counts a
  still start as pending so its early progress is never adopted as the card's export), and
  `reports` are kept per job, so a still can start, report and finish while a video exports
  without touching its card. Each end gets one toast per `ExportErrorKind`, or on success the file
  name and size with *Show in folder* and *Play* (*Open* for an image; `ExportedFileButtons`,
  `exportedFile.ts`: `revealExportedFile` / `openExportedFile` with `done.path`, failures as
  toasts: moved or deleted, Explorer or no app, else the generic wording). A finished video or
  audio export also leaves the card in a done state with the same buttons (`done`) until
  dismissed or the next export starts. `QuitExportDialog` asks before quitting during a video or
  audio export (`requestClose` cancels it and waits up to 2 s); a still never counts, like Rust's
  `QuitRequested.exporting`.
- Preview controls (task 0340): `previewStore` (`features/preview/`) holds the quality (saved in
  `localStorage` as `preview.quality.v1`, sent with `setPreviewQuality` at start-up and on change),
  the zoom/pan view (`previewView.ts` math; `setPreviewView` at most once per frame; Ctrl+=/-/0,
  Ctrl+wheel, drag to pan when zoomed: a left drag only off every layer, a middle drag always),
  the layout of the paused frame (`layout`, from `previewLayout`, task 0360) and full screen (`getCurrentWindow().setFullscreen`, the
  preview area becomes `fixed inset-0` over the still-mounted panels, F toggles, Escape leaves).
  Hover skimming (`timeline/skimming.ts`) sends `setSkim` at most once per frame while paused and
  `null` on leave, press or blur; `uiStore.skimming` toggles it. Source preview (double-click,
  Enter or "Preview in player" in the media bin) calls `setPlaybackTarget({ kind: "media" })`;
  `playheadStore.source` mirrors media ticks while the timeline time stays put, and Escape or
  "Back to timeline" returns. `KeyBinding.when(ctx)` lets Escape resolve in order: leave full
  screen, leave the source preview, deselect.

## 3. Stores

Zustand. React components subscribe to slices; the timeline canvas subscribes to the vanilla stores
directly, so a drag or a playhead move does not re-render React.

| Store | File | Kind | Holds |
|---|---|---|---|
| `projectStore` | `stores/projectStore.ts` | `create` | the last `ProjectState` from Rust; `apply` ignores an older `revision` |
| `appStore` | `stores/appStore.ts` | `create` | `AppInfo`, `previewOccluders`, `gpuNotice`; `reportError` logs a failure and shows an error toast; `run()` wraps a command and reports a rejection |
| `toastStore` | `stores/toastStore.ts` | `create` | the shown toasts (oldest first, at most 4; a repeated message moves to the end with a count) |
| `uiStore` | `stores/uiStore.ts` | `create` | `view`, `started`, dialog flags, the left panel tab (`leftTab`), media panel layout/sort/filter, panel collapse mirror, `layoutVersion`, timeline `snapping`, track height, thumbnail size, ripple trim, markers panel open, rename request (persisted preferences in `localStorage`) |
| `useCaptionStore` | `features/captions/captionStore.ts` | `create` | the auto captions dialog, the running transcription, the captions panel's track, *Apply to all captions*, the caption field caret |
| `selectionStore` | `stores/selectionStore.ts` | `createStore` | selected clip ids **or** one selected gap **or** one selected cut (`{ clip }`, the clip before it; task 0550); pruned after every `project-changed`, cleared when another timeline is open (`timelineKey`) |
| `playheadStore` | `stores/playheadStore.ts` | `createStore` | mirror of the engine transport from `playback-tick`: time (flicks), state, rate, loop, dropped frames, the newest seek generation; `seekTo` / `stepTo` move it optimistically and send `seek` / `stepFrames` |
| `timelineViewStore` | `stores/timelineViewStore.ts` | `createStore` | timeline viewport (scroll, zoom), lane width and the in/out `range`, all kept per timeline (main and each compound clip) of the open project; read by the canvas, the zoom slider and the navigation/zoom actions |
| `importStore` | `stores/importStore.ts` | `create` | running import/background jobs, per-file results, the last import summary |
| `jobStore` | `stores/jobStore.ts` | `create` | every unfinished job Rust lists (`JobList`, start order) with live progress and the *cancelling* flag; `applyList` drops a list whose `revision` is not newer, progress of an unlisted job is ignored |
| `proxyStore` | `stores/proxyStore.ts` | `create` | the proxy state per media id (`applyStates` drops states whose `revision` is not newer) and `layers`, the number of preview layers drawn from proxies |
| `renderCacheStore` | `stores/renderCacheStore.ts` | `createStore` | the latest `RenderCacheView` (an older `projectRevision` is ignored, the same one replaces), the revision that opened the shown timeline (older views are of another project or compound level: no strip) and the one of the last edit (older views are stale; a save is not an edit) |
| `mediaDragStore` | `stores/mediaDragStore.ts` | `create` | the media item being dragged from the panel to the timeline |
| `relinkStore` | `features/media-bin/relinkStore.ts` | `create` | the relink dialog's target and per-file outcomes |
| `preferencesStore` | `features/preferences/preferencesStore.ts` | `create` | the preferences dialog's draft and the applied `Preferences` |
| `useUpdateStore` | `features/updater/updater.ts` | `create` | the update prompt: found release, download progress, ready/failed (pure `reduceUpdate` in `updateState.ts`) |

The two stores outside `stores/` belong to the feature that owns them; the shared ones live in
`stores/` because several features read them.

Rules:

- **The project is read-only in the UI.** Nothing mutates `projectStore.state`; every change is a
  command and comes back as `project-changed` ([03](03-edit-model.md) §1).
- **Selection is UI state; the playhead is the engine's.** Neither is in the model, in history or
  saved. Commands receive selected ids explicitly. The playhead is owned by the Rust transport
  (task 0330): the UI moves it optimistically with `seekTo` / `stepTo`, then follows
  `playback-tick`, ignoring ticks older than the newest seek generation and holding ticks while a
  seek is unanswered; while playing it draws `time + elapsed x rate` (capped at 50 ms).
- `projectStore.apply` drops a state whose `revision` is not newer, because events may arrive out of
  order ([05](05-ipc-contract.md) §3).

## 4. The sync layer

```
ui/src/ipc/projectSync.ts   events → stores, startup sequence
ui/src/ipc/jobSync.ts       job events → importStore + jobResults
ui/src/ipc/jobListSync.ts   jobs-changed + job-progress → jobStore
ui/src/ipc/proxySync.ts     proxy-states-changed + proxy-layers-changed → proxyStore
ui/src/ipc/renderCacheSync.ts  render-cache-changed → renderCacheStore
ui/src/ipc/jobFailure.ts    toast for a failed job the user started
ui/src/ipc/jobResults.ts    correlates media-job-report with job-finished for features that await a job
ui/src/ipc/gesture.ts       coalesced gesture transport (ADR-0006)
ui/src/ipc/media.ts         media:// URLs with ?v=previewVersion
ui/src/ipc/errors.ts        kind → translated text; diagnostics only to the console
```

- `startProjectSync` subscribes **before** fetching, so no change is missed in between. It cancels a
  gesture a previous webview may have left open (a reload would otherwise make every edit fail with
  `invalidEdit`/gesture-in-progress), then fetches the project and app info.
- The startup order is: first state → launch path → `started` → recovery prompt. Recovery is offered
  over whichever view ends up showing.
- `describeError` translates only `IpcError.kind`; the English `message` goes to `console.error` for
  developers and is never shown to the user (ADR-0003 §4-5).
- `mediaUrl`, `posterUrl`, `filmstripTileUrl`, `waveformUrl` centralise the `media://` URL shape; no
  component builds one by hand.

## 5. One action registry

`ui/src/features/editor/actions.ts` is the single source for every user command:

```ts
export type Action = {
  id: ActionId;
  label: string;
  menuLabel?: (ctx: ActionContext) => string;   // "Undo Trim Clip"
  shortcuts?: readonly KeyBinding[];            // first shown, all listed in the reference
  blockDefault?: boolean;                       // block the WebView default even when ignored
  scope?: "timeline";                           // ignored inside a panel with data-shortcut-scope
  enabled?: (ctx: ActionContext) => boolean;
  run: () => void | Promise<void>;
};
```

`ACTIONS` is a flat array; everything else is derived from it:

| Derived thing | Function |
|---|---|
| Menu bar contents | `MENUS` references action ids; `menuModel` builds the labels, checks and enabled state |
| Keyboard handling | `findShortcut` / `handleShortcut` |
| Shortcut reference dialog | `shortcutGroups` |
| Tooltips | `actionTooltip` / `shortcutLabel` |

`ActionContext` gathers the flags an action needs: `loaded`, `editorOpen`, `clipsSelected`,
`gapSelected`, panel/dialog state, `magnetic`, `canUndo`, `canRedo`, … `useActionContext()` subscribes
a component to exactly the flags it reads.

Shortcut dispatch rules (`shortcuts.ts`):

- ignored while typing in an input, textarea or contenteditable;
- ignored inside an open menu or dialog (`role="menu"`, `dialog`, `alertdialog`), so Ctrl+Z cannot
  edit the project behind a modal;
- timeline-scoped actions are ignored inside a panel with `data-shortcut-scope` (the media bin has
  its own keys), so keys follow focus;
- `blockDefault` still blocks the WebView default (Ctrl+N new window, Ctrl+O/S file dialogs) even
  when the action itself is ignored;
- an event another handler already consumed (`defaultPrevented`, e.g. Escape cancelling a drag) is
  left alone;
- a disabled action only blocks the default, it does not run.

Platform (`lib/platform.ts`, detected once from `navigator`; ADR-0010 §11): a binding's `mod` is
Ctrl on Windows (the Windows key also matches, as before) and ⌘ on macOS, where ⌃ never matches
and Backspace (⌫) matches `Delete` bindings. Labels are `Ctrl+Shift+S` on Windows and Apple glyphs
without a separator on macOS (`⇧⌘S`, `⌫`, `←`). Ctrl+wheel zooms everywhere, ⌘+wheel too on
macOS. On macOS the native menu (src-tauri) owns ⌘Q, ⌘W, ⌘H, ⌥⌘H, ⌘M and ⌃⌘F, and also has
text Undo/Redo/Cut/Copy/Paste/Select All items: WKWebView hands the keydown to the page first and
to the menu only if the page did not `preventDefault()` it, so a shortcut `handleShortcut` consumes
never fires the menu item too, while one it ignores in a text field reaches the native item. The
in-window `MainMenu` stays on macOS, since the native menu holds none of the editor's actions.

Actions: File (home, new, open, save, save as, import, project settings, exit), Edit (undo, redo,
cut, copy, paste, duplicate, split, delete, ripple delete, trim left/right, group (Ctrl+G), ungroup
(Ctrl+Shift+G), combine, uncombine and open a compound clip, link toggle, detach audio, freeze frame (Shift+F), reverse (toggle),
add text (T), edit text (Enter, the one selected title), magnetic, select all, deselect, history panel,
preferences), View (media bin, inspector, history panel, zoom in/out/to fit,
go to start/end, previous/next edit point, frame step back/forward by 1 and 10, reset panel layout,
keyboard shortcuts), Help (keyboard shortcuts). An action may appear in several menus but is
registered once.

## 6. The timeline

`ui/src/features/timeline/` splits into pure modules and one canvas component:

| Module | Responsibility |
|---|---|
| `geometry.ts` | time ↔ pixel, zoom limits, viewport, zoom anchor, zoom to fit, logarithmic slider mapping, reveal a time; all time in integer flicks |
| `navigation.ts` | frame step on the project frame grid, last frame, edit points (0, end, clip boundaries on all tracks), previous/next edit |
| `navActions.ts` | the navigation and zoom actions: Left/Right through `stepFrames`, Home/End and edit points through `seekTo(..., "exact")`, then scroll the playhead into view |
| `autoScroll.ts` | page-style auto-scroll while playing (forward and reverse), held off during a pointer drag and 1.5 s after a wheel scroll or zoom |
| `hitTest.ts` | what is under the pointer: ruler, clip body/edge, lane, gap; drag threshold |
| `selection.ts` | click / Ctrl-click / Shift-click / marquee selection, `D`, select beyond the playhead, pruning. All of them expand with `withCompanions` (links and clip groups to a fixed point, like Rust's `expand_selection`); `withLinked` (links only) is for trims, which ignore groups |
| `linking.ts` | **pure** rules for what the UI offers: link toggle, `canGroup` (two or more clips with companions, not exactly one whole group already), `canUngroup`, detach audio, replace media |
| `gap.ts` | find the gap under the pointer; describe a selected gap |
| `snapping.ts` | snap candidates (clip edges, playhead, 0) and the nearest within a pixel budget |
| `editDrag.ts` | **pure** move/trim planning: `planMove`, `moveValue`, `planTrim`, `trimValue`; a move takes linked and grouped clips along and changes track only when all of them are on the anchor's track or linked to a clip there (the rule of `MoveClips`), else it is in time only; there is no local ghost: every member is drawn where Rust's gesture draft puts it, also when a main-track drop snaps; snap targets are 0, the playhead, timeline markers, and the edges and clip markers (beat markers) of clips not being dragged |
| `pointer.ts` | the pointer state machine: seek → clip / lane → move / trim → done |
| `drop.ts` | file and media-panel drops: target track, start, placement |
| `addActions.ts` | add media / colour at the playhead, append, drop placement |
| `editActions.ts` | split, delete, ripple delete, trim to playhead, copy/cut/paste/duplicate, magnetic, freeze frame, reverse, markers, `addBeatMarker` (**B**: one `addMarker` per tap at the drawn playhead, a toast when no clip with sound is under it) |
| `TrackHeaders.tsx` | the header column; video and audio tracks get the track volume button (`VolumePopover`, `setTrackVolume`, works on locked tracks, double-click resets to 100 %) and a 3 px level meter along the bottom (F2.81, F2.82) |
| `renderer.ts` | canvas 2D drawing: ruler, lanes, clips (filmstrip, waveform, label shade, speed/reverse/freeze badges, link and group markers), gap, offline hatch, drop ghost, snap line, marquee |
| `cacheStrip.ts` | the render cache strip: ranges in view → whole-pixel bars (at least 2 px), the state under a pixel, drawing |
| `clipVisuals.ts` | source range → filmstrip frame/tile mapping (`clipSourceMap`: `sourceIn .. sourceEnd`, mirrored when reversed, one frame for a freeze; `sourceAt` interpolates in `ClipView.speedCurve.map` for a clip with a speed curve, the mapping itself stays in Rust), waveform zoom levels (`buildPeakLevels`), filmstrip and waveform drawing |
| `transitions.ts` | **pure** transitions (task 0550): cuts of a video track (`cutsOf`, `locateCut`), the window `[cut - floor(d/2), cut + ceil(d/2))`, the no-handle bands from `ClipView.handles` (`missingBands`), block span and rows (lower half of the clip body, at least 12 px), `transitionHit` (edges / body), `cutAtEdge`, `cutDropTarget` (nearest cut within 32 px for a library drag), `edgeDragDuration` (absolute duration, twice the drag, whole frames, at least `MIN_TRANSITION_FRAMES`) and `applyToAllClips` |
| `keyframeMarks.ts` | **pure** keyframe diamonds of the selected clips (task 0520, F2.58): one per clip-local time (all properties), drawing position, hit-testing, press selection (`pressMarks`), and the `moveKeyframes` offset of a drag (`keyDragOffset`: whole frames rounded like Rust, snapped to playhead / markers / clip edges, `clipOffset` clamps per clip as Rust does) |
| `volumeLine.ts` | **pure** volume line ("rubber band", F2.80) on clips with sound (`clip.audio` set): its y on the inspector slider's linear scale (bottom 0 %, top 400 %, 100 % a quarter up), `volumePath` (a static line, or the keyframed curve: held before the first and after the last point, `linear` a line, `hold` a step, named/custom easings a Bézier through the segment box, exact because y is linear in gain), `drawnGainAt` (draw-only, for the fade knees), `volumeLineHit` (clip body only, within 4 px of the drawn curve; `locked` and `animated` flags), `volumePointHit` (6 px points, also at the clip edges), `volumeToggleTime` (Ctrl/Cmd+click time), `volumePointDrag` (time on timeline frames, snapped to the clip's edges, the playhead and markers, clamped into the clip; value like `volumeDragGain`), `volumeDragGain` (relative to the press, absolute gain sent, 100 % detent, Shift = tenth speed) and the percent/dB readout |
| `fadeHandles.ts` | **pure** fade handles (F2.79): knee and handle x at `start + fadeIn` / `end − fadeOut`, `fadeHandleHit` (top 8 px band of the body, unlocked tracks, lanes ≥ 28 px), `fadeDragValue` (whole frames unless Shift, `0..=duration − otherFade`) and the "Fade in 1.2 s" readout |
| `beatMarker.ts` | **pure** beat markers (F2.85, **B**): `beatTarget` (selected clip with sound under the playhead, else the topmost unlocked audio track's clip, else the main track's clip with sound) and `beatOffset` |
| `retime.ts` | which clips can be retimed (video and audio media), badge texts, freeze-frame target, reverse toggle state |
| `productCache.ts` / `clipMedia.ts` | bounded LRU caches of decoded filmstrip tiles (`ImageBitmap`) and waveform levels, keyed by media id + `previewVersion` + tile; loads off the draw path, `503` backoff |
| `Timeline.tsx` | track headers, toolbar, canvas, subscriptions, `ResizeObserver` |

```mermaid
stateDiagram-v2
  [*] --> idle
  idle --> seek: pointerdown on ruler
  idle --> clip: pointerdown on a clip
  idle --> lane: pointerdown on empty lane
  clip --> move: move past DRAG_THRESHOLD (body, unlocked)
  clip --> trim: move past DRAG_THRESHOLD (edge, unlocked)
  clip --> volume: move past DRAG_THRESHOLD (on the static volume line, unlocked)
  volume --> done: pointerup (commit) / Escape / blur (cancel)
  clip --> point: move past DRAG_THRESHOLD (on a volume keyframe point, unlocked)
  point --> done: pointerup (commit) / Escape / blur (cancel)
  clip --> fade: move past DRAG_THRESHOLD (on a fade handle, unlocked)
  fade --> done: pointerup (commit) / Escape / blur (cancel)
  clip --> idle: pointerup after Ctrl/Cmd+press on the volume line or a point (toggleKeyframe)
  idle --> key: pointerdown on a keyframe diamond
  idle --> transition: pointerdown on a transition block (selects its cut)
  transition --> transitionDrag: move past DRAG_THRESHOLD (edge, unlocked)
  transitionDrag --> done: pointerup (commit) / Escape / blur (cancel)
  key --> keyDrag: move past DRAG_THRESHOLD (unlocked)
  key --> idle: pointerup (selects the diamond, seeks to it)
  keyDrag --> done: pointerup (commit) / Escape / blur (cancel)
  lane --> lane: marquee while held
  move --> done: pointerup (commit) / Escape / blur (cancel)
  trim --> done: pointerup (commit) / Escape / blur (cancel)
  seek --> idle: pointerup
  clip --> idle: pointerup (a click selects; on a trim zone next to a cut it selects the cut)
  lane --> idle: pointerup (selection)
  done --> idle: pointer released
```

- A press becomes a drag only past `DRAG_THRESHOLD`, so a click never sends a gesture.
- Press hit order on the lanes: keyframe diamonds, transition blocks, fade handles, volume points,
  the volume line, then clip trim zones and body.
- The volume line of a clip with sound is dragged up/down as one `setClipProperty` volume gesture
  (`at` null), with a percent/dB pill next to the pointer; a double-click on it resets to 100 %.
  A keyframed volume is drawn as its curve with points: a point drags in time and value as one
  `setVolumeKeyframe` gesture (`key` = its time at the press; Shift fine value, Alt no time
  snapping); a segment between points does not drag (cursor `copy`); Ctrl/Cmd+click on the line or a
  point sends `toggleKeyframe` (adds or removes a point, selection untouched); right-click a point →
  **Delete point** (`removeKeyframes`).
- Fade handles (7 px squares at the top of the body of clips with sound) drag inward as one
  `setClipProperty(fadeIn / fadeOut)` gesture with a "Fade in 1.2 s" pill; the fade is drawn as a
  ramp from the body's bottom corner to the volume line, the area above it shaded. Handles on
  locked tracks are drawn dimmed and not hit.
- `pointer.ts` computes absolute values with the pure functions and hands them to `beginGesture`
  ([§7](#7-gestures)); it never builds a delta command.
- The canvas redraws on `requestAnimationFrame`; `projectStore`, `selectionStore` and `playheadStore`
  are subscribed imperatively, so a drag or playback does not re-render React components. The
  playhead has a narrow canvas of its own above the lanes (`playheadLayer.ts`): while playing it is
  extrapolated and drawn every animation frame, and the lanes are redrawn only when they change (an
  edit, a scroll, a loaded tile). While playing, blue sparks run through its
  swaying roots and gold ones up the line (the other way in reverse); after a pause this settles in 0.6 s and no more frames are asked for. Unlike
  the backdrop it also moves under `prefers-reduced-motion`, on purpose (the owner's choice).
  The transport bar's timecode is written to the DOM from a store subscription for the same reason.
- Transport actions (`features/preview/transport.ts`, registry ids `play-pause` Space,
  `shuttle-reverse` J, `shuttle-pause` K, `shuttle-forward` L, `loop`) only send the command; the
  new state arrives as a tick.
- A drop from Explorer is two steps: import (job), then `addClips` at the drop position, as one
  history entry for the placement.
- Tracks are drawn top to bottom as the model orders them; a clip's `visual`/`audio` are `null` where
  the model has none, and offline media is hatched.
- Clip pictures: video clips show filmstrip frames for their used source range
  (`sourceIn .. ClipView.sourceEnd`, stretched over the clip's width, so a 2× clip shows twice the
  source; mirrored when reversed), freeze-frame clips repeat the frame at their `sourceTime`, audio
  clips and video clips that still play their sound show the waveform (under the filmstrip on video
  clips) over the same range. Retimed, reversed and freeze clips get badges ("2×", "Reverse",
  "Freeze", a wave for a speed curve) after their length. The draw path only calls `ProductCache.get`
  (no decoding, no awaiting, no allocation on a hit); a miss queues a load, the most recently drawn
  products load first (at most 4 at once), products scrolled away before loading are dropped from
  the queue, and a finished load requests a redraw. Tiles hold at most 128 MB, waveform levels 48 MB.
- Keyframes (task 0520): the selected clips draw a diamond per keyframe time near their bottom
  edge; selected diamonds (`stores/keyframeSelectionStore.ts`, UI-only, dropped with their clip's
  selection) use the selection colour. A diamond drag is one `moveKeyframes` gesture of every
  property's keyframe at the dragged times; the selection follows each accepted update and goes back
  on cancel. Right-click on a diamond: easing presets, "Custom curve…" (opens the inspector) and
  delete. Delete with diamonds selected removes their keyframes (`delete-keyframes`, a `when`
  binding ahead of `delete`); Alt+K toggles keyframes at the playhead and Alt+[ / Alt+] go to the
  previous / next keyframe (bindings also match `KeyboardEvent.code`, because ⌥ changes the typed
  character on macOS). The motion path is drawn by the native overlay for the one selected clip
  with handles whose position has two or more keyframes; the UI only sends the selection.
- Zoom: Ctrl+wheel anchors at the pointer; the toolbar slider (logarithmic) and `+`/`-` anchor at the
  playhead while it is visible, else the lanes' middle; zoom to fit (Shift+Z, toolbar) shows 0 to the
  timeline end.

## 7. Gestures

`ui/src/ipc/gesture.ts` is the transport half of ADR-0006 ([03](03-edit-model.md) §4):

- at most one `update` per animation frame, coalesced to the latest value;
- never more than one request in flight, so a slow backend gets fewer, fresher updates;
- **all** gesture traffic on one queue, so a pending update can never arrive after its `commit` or
  `cancelGesture`, nor after the next gesture started;
- Escape (capture phase), window blur and lost pointer capture cancel;
- a failed `commit` reports the error and cancels the still-open Rust gesture;
- starting a new gesture cancels the previous one; only one is active at a time.

A keyboard nudge or a typed value is a single `commit` with no updates.

## 8. Media panel, preview and dialogs

**Media bin** (`features/media-bin/`): search, kind filter and sort over `project.media`; grid or
list; poster, filmstrip and waveform drawn from `media://`; drag to the timeline; import jobs with
progress and Cancel; a background-preview indicator with no Cancel; an import result toast that stays
until read (or 4 s when every file was added); a missing-media notice that opens the relink dialog.
`browse.ts`, `selection.ts`, `skim.ts`, `waveformDraw.ts`, `dropTarget.ts` are pure and tested.

**Search by content** (F4.22, task 0960, design `content-search.md` §7): *Content* in the media toolbar sets
`uiStore.mediaSearch`, and `ContentResults.tsx` takes the place of `MediaBrowser`: the download offer, the found moments
(picture from the filmstrip, a click plays the media there), *Find similar pictures* and the state of the index.
`contentSearch.ts` holds the status, the running job and the newest answer; it starts the job once per set of media
(`mediaSignature`); `startContentSearchSync` (from `App`) feeds the events.

**Extract audio** (F2.77): the media bin's context menu runs `extractAudio` on the selected online
videos with sound (`extractAudio.ts`); the job shows in the import jobs list and its outcome in the
import result toast.

**Audio mixing UI** (`features/audio/`, design `audio-basics.md` §6.3): `meters.ts` keeps one
meter channel per key (track, master left/right, recorder input) from `audio-levels`
(`startMeterSync` in `App`): dB floor −60, 1 s peak hold, 24 dB/s fall-off in an rAF loop that
stops when everything is silent, and a clip latch until clicked. `LevelMeters.tsx` subscribes with
ref callbacks and writes `transform` / colour straight to the DOM, so playback re-renders nothing.
`MasterStrip.tsx` (28 px, right of the lanes, outside the vertical scroller) holds the stereo
master meter with dB ticks, the clip light and the **Master** button; `VolumePopover.tsx` (track
and master) is the inspector's volume `SliderField` in a shadcn `Popover`, hiding the native
preview while open (`usePreviewOccluder`).

Master limiter and loudness (design `audio-polish.md` §6.1–6.3): the master popover's `footer`
holds the **Limiter (−1 dBTP)** checkbox (`LimiterSwitch`, `setMasterLimiter`, checked from
`project.masterLimiter`). `meters.ts` also keeps the limiter's gain reduction from
`audio-levels.reduction` (`feedReduction` / `decayReduction`: held 1 s, then 24 dB/s), drawn as a
2 px `bg-limiter` bar hanging from the top of the master meter (0 … 12 dB) with a "Limiter: −x dB"
tooltip. `loudness.ts` is a Zustand store plus pure helpers (`formatLufs`, `buttonValue`,
`verdict` → onTarget / louder / quieter / silent with `stale` when `ProjectState.revision` passed
the measurement's, `hardLimiting`): `startLoudnessSync` (in `App`) keeps the last non-null
`audio-levels.loudness` (a `null` keeps it; a different project id clears it), follows the
`measureLoudness` job's `job-progress` and remembers its `loudness-report` until `job-finished`
(`waitForJob`), so a superseded or cancelled job changes nothing. `LoudnessButton` (timeline
toolbar, right group before the zoom controls) writes "−15.2 LUFS" straight to the DOM from the
store and the transport state (short-term while playing, momentary for the first 3 s, the last
play's integrated dimmed after Stop). Its popover, `LoudnessPanel`, lists the live values (true
peak red above −1 dBTP) and the **Whole timeline** section: Measure loudness, progress, the
result with the verdict against the measurement's target (−14 LUFS), **Set master to −14 LUFS**
(`setMasterVolume(suggested, "commit")`, hidden while stale) and the "limiter will work hard"
hint above +6 dB. A finished export with sound shows its loudness on the export card
(`ExportProgress`) and, with the verdict, in the toast detail (`outcome.ts` `doneDetail`).

**Pro audio** (task 0730, design `pro-audio.md` §6): `MixerPanel.tsx` is opened by the mixer button in
the timeline toolbar (`uiStore.mixerOpen`), one row per video and audio track (mute, meter, volume,
pan, popovers for equaliser, compressor and ducking) and the master. `audioFx.ts` (**pure**) fills in
the neutral values Rust leaves out and holds presets, ranges and formats; `fxFields.tsx` are the
equaliser and compressor fields shared with the inspector's `AudioEffectsSection`. `soundJobs.ts` is
the store of the one running sound job (`startSoundJob`, `cancelSoundJob`, the remembered loudness
target) and shows the result as a toast; `SoundJobButton` turns into progress while it runs.
`headerTracks.ts` compares the strip by value, so an edit elsewhere re-renders no header.

**Inspector** (`features/inspector/`, clip-speed-audio design §6): with no clip selected it shows
the project (name, settings, length) and the **Canvas** section; otherwise the clip sections in
`registry.ts` (`SECTIONS`: Text, Captions (caption clips only), Font, Paragraph, Gradient, Stroke,
Shadow, Background, Glow, Highlight (caption clips only) for titles and captions, then Read aloud (titles and captions), Transform,
Animation, Filter, Adjust, Audio, Audio effects, Speed, Duration). `sections.ts` decides which show: a link group counts as one selected item, a section shows when every item has a clip it
applies to (`applies`), and it edits every selected clip it applies to; `single` sections (Duration,
sent as `trimClip`) need exactly one. Values come from the model (`shared`: the first value and
whether the others differ, shown as "Mixed"); clips on a locked track disable the controls.
The Audio section's **Channels** select (stereo / left only / right only / mono / swap,
`setClipProperty` `channels`, reset with `resetClipProperties(["channels"])`) shows "—" for mixed
selections and is hidden when every selected clip's media has a one-channel audio stream.

- `fields.tsx`: `SliderField` (Radix slider + number field, optional `actions` in its label row),
  `ValueField<T>` (typed text → value; `NumberField` is its number form), `CheckField`,
  `ResetButton` (the per-property reset icon) and `FieldGroup` (a labelled group of fields). A slider
  drag is one ADR-0006 gesture driven by `sliderGesture.ts` (opens on the first value change,
  `update` per animation frame through `beginGesture`, `commit` with the last value on pointer-up,
  cancel on Escape, blur, lost capture or unmount); a keyboard step, a typed value (Enter or blur;
  Escape discards) and a preset are one `commit`.
- `values.ts`: volume in percent (0–400 %, detent at 100 %) with a dB readout, speed factor ↔
  `Speed` percent (rounded and clamped to 10..=10000 before sending), the logarithmic speed slider
  (0..1000, detent at 1×), fades in seconds clamped to the room left by the other fade, durations
  rounded to whole frames.
- `transformValues.ts` (pure, tested): position fraction ↔ canvas pixels (`x × width`, `y ×
  height`), signed scale ↔ percent (magnitude clamped to `CLIP_SCALE_MIN..=CLIP_SCALE_MAX`, sign
  kept, 0 % → 1 %) on a logarithmic slider (1 %..10 000 %, detent at 100 %), `scaleWith` (aspect
  lock: the other axis keeps its ratio to the edited one, so uniform stays uniform and a mirrored
  axis stays mirrored), `rotate90` (+90°, wrapped by whole turns past 360°), opacity and blur in
  percent, crop insets in percent (each clamped to `1 − opposite − 1 %`), `cropForRatio` (centred
  insets of a display-oriented `width × height` source for a ratio; `null` = Free = no crop),
  `activeCropPreset`, `isOffDefault` (a reset would change something: off the default or keyframed),
  and `#rrggbbaa` colours (native-input `#rrggbb` keeps the alpha; typed `#rgb`, `#rrggbb`,
  `#rrggbbaa`).
- **Transform** (F1.70–F1.75, F1.84, F1.85; `applies`: `clip.visual != null`, listed first):
  position X/Y in canvas pixels (number fields), scale with an aspect-lock toggle (UI state,
  starts on when every clip is uniform; locked shows one Scale slider, unlocked width and height),
  rotation (−360..360 slider, any typed angle) with a Rotate 90° button, opacity, flip H/V toggles,
  crop (four inset fields plus Free / 16:9 / 9:16 / 1:1 / 4:3, which need every clip's source to
  have a known size of the same shape) and fit (Fit / Fill / Stretch). Crop and fit only show and
  only send for clips with a picture from a file (`hasPicture`: not colour or text clips). Sliders
  are `setClipProperty` gestures; fields, toggles, presets and Rotate 90° one commit. One value goes
  to every selected clip, so editing one axis of a vector property (position, scale, crop, flip)
  sends the first clip's other components. Each property row has a reset icon (enabled when some
  clip is off the default) sending `resetClipProperties(clips, [key])`; **Reset all** sends the
  seven visual keys (`VISUAL_KEYS`), never the audio ones. The preview moves, scales and rotates
  with the same values (task 0360, below); crop stays an inspector feature.
- **Animation** (F2.48-F2.52, task 0580; `applies`: `clip.visual != null`, after Transform):
  three rows (`in`, `out`, `combo`), each a native select of the installed animation packages that
  fill the slot (`clipAnimation.ts` filters and sorts by localized name) plus a clear button; the
  package's `defaultDurationMs` is used on apply, and a duration field (`setClipAnimationDuration`,
  a gesture) shows for in/out and a looping combo. Setting a combo replaces in and out (and either
  replaces a combo) in Rust, one undo step; a non-looping combo runs for the whole clip (no
  duration field); a short clip's in + out windows are noted as scaled. Library tiles of animation
  packages apply to the selection on click (`LibraryPanel.tsx`).
- **Filter** and **Adjust** (F2.28-F2.36, task 0540, design `effects.md` "Task 0540 decisions";
  `applies`: `hasLooks`, clips that draw and adjustment clips, which show only these two and Clip).
  Pure logic in `features/looks/looks.ts` (tested): the clip's filter / `adjust` instance by package
  kind from the catalog (`lookOf`; `adjust` is also recognised by id when the package is missing),
  the Adjust groups Light / Colour / Tone / Detail / LUT built from the package's `ParamInfo`
  (`adjustGroups`; an unknown float parameter goes to Other), percent sliders ×100
  (`sliderScale`), displayed values (evaluated when keyframed), `effectKeyframeToggle` (the
  diamond of `AnimTarget::Effect`, `mix` for a filter's intensity), the missing-LUT count, preset
  names and where a library drop lands (`lookDrop`, `adjustmentTrackFor`). Commands in
  `looks/lookActions.ts`; refs are looked up from the latest project state when a value is sent.
  *Filter* (`FilterSection.tsx`): "None" (`removeEffects`) and the filter tiles by category (preview
  strip, `addEffect`, which replaces the clip's filter), the intensity slider (`setEffectParam`
  `"mix"`, a gesture with the playhead as `at`) with its diamond, the eye toggle
  (`setEffectEnabled`) and Apply to all (`applyEffectToAll`, one clip that draws). *Adjust*
  (`AdjustSection.tsx`): Auto enhance (`autoAdjust`, media and freeze clips only, disabled while it measures), Reset (`resetEffect`,
  the LUT stays), Apply to all, the eye toggle, collapsible groups of sliders with diamonds (HSL and
  Curves, task 0760, start closed; `CurvesGroup.tsx` has no diamonds, curves are not keyframed), the
  LUT picker (project LUTs, `setEffectLut`; "Import .cube…" through `openDialog` → `importLut`;
  a missing LUT shows a badge and "Locate…" → `relinkLut`) and the user's presets
  (`looks/presetStore.ts`: `listPresets` once, an inline name field for `savePreset`,
  `applyPreset`, `deletePreset`; not undoable). On a clip without `adjust` the sliders show the
  neutral defaults: a typed value is one `addEffect` with that value as a setting, a drag first
  adds a neutral `adjust` (its own undo step) and the drag's updates start once it exists.
  `lookFields.tsx` holds the shared slider, diamond and eye toggle; `useAnimationState` also
  evaluates clips whose look parameters are keyframed (`hasEffectAnimation`). Effect keyframes do
  not appear as timeline diamonds yet.
- **Effects** (F2.38-F2.43, task 0570, `EffectsSection.tsx`, one clip at a time, also on effect
  segments): the clip's stack of `effect` packages in render order (`features/effects/effectStack.ts`:
  `stackEntries` leaves out filters, `adjust` and hidden packages such as `mask` and `chroma-key`,
  which keep their own sections, and lists uninstalled instances so they can be removed). "Add
  effect" is a menu by category (`addEffect`, appended); each row has the eye toggle
  (`setEffectEnabled`), up / down (`moveEffect` to the neighbouring row's index, `moveTarget`),
  remove and reset, the intensity and every manifest parameter with a widget by type (float and
  int sliders, bool check box, choice select, colour field, a point as X / Y percent sliders) and a
  keyframe diamond on animatable ones. Library effect tiles apply to the selected clips on click and
  drag with the pointer: onto a clip they append to its stack, onto empty track space they become an
  effect segment (an adjustment clip holding the effect, `addAdjustmentClip`).
- **Blur faces** (F3.39, task 0765, design `face-tracking.md` §6, `FaceBlurRow.tsx` at the top of
  Effects, only for clips showing a video or image file or a freeze frame): Blur / Mosaic and a
  strength slider (range from the `privacy-blur` manifest, remembered for the session in
  `features/effects/faceBlur.ts`, not a preference), and the button (`startFaceBlur`; disabled with
  the reason while another analysis runs, the track is locked or the media is offline). While the
  analysis of this clip runs the row shows progress (`detectingFaces`) and Cancel (`cancelJob`).
  `startFaceBlurSync` (started in `App`) feeds `jobProgress` and `faceBlurReport`; the end comes
  through `waitForJob`: a toast "Blurred N faces" (plus the faces skipped over the cap) or "No
  faces found", nothing after a cancel, else the error. The added `privacy-blur` instances appear
  as ordinary effect rows through `project-changed`.
- **Choosing faces** (task 0775, design `region-tracking.md` §14, `FaceList.tsx` under the row).
  "Find faces" (`startFindFaces`, the same job state with `action: "find"`) blurs nothing; the toast
  counts the faces and warns when some passed each other, because one person then has several rows.
  The list shows the clip's regions of kind `face`: picture (`faceUrl`), number, tick, name
  (`RegionName.tsx`, shared with tracked objects), "blurred" (`EffectInstanceView.region`) and Delete.
  The ticked set, which clip's list is open and whether the boxes are shown are UI state in
  `features/tracking/faceChoice.ts`; nothing is ticked at first. "Blur selected"
  (`blurTrackedRegions`) takes up to 8. While the list is open `overlaySync` sends `faces`, and a
  click on a box ticks the smallest one under the pointer (`hitFace`); handles come first.
- **Tracked objects** (F3.38, task 0766, design `region-tracking.md` §7, `TrackedObjectsSection.tsx`
  under Blur faces, only for clips of a video file): "Track object" (disabled with the reason while
  a tracking job runs, the track is locked, the media is offline or the playhead is off the clip)
  arms the draw mode in `features/tracking/objectTracking.ts` (`drawing`, `draft`, `job`,
  `selected`; UI state only). The box is dragged on the preview (`pointer.ts`, below) and the
  release calls `startObjectTracking` with the playhead as `at`; the section then shows progress
  (`trackingObject`) and Cancel. `startObjectTrackingSync` (from `App`) feeds `jobProgress` and
  `objectTrackingReport`, and leaves the draw mode on play or when the armed clip is deselected;
  the end comes through `waitForJob`: the new row is selected and a toast says "Object tracked",
  the covered part (`formatTenths`) when the object was lost, or why nothing was stored
  (`noDetail`, `lostAtStart`). Rows list `ClipView.trackedRegions` with names from
  `ProjectView.trackedRegions` (`regionLabel`: the name or "Object N"); a click selects one (its box
  is drawn yellow on the paused preview), a double-click or F2 renames it, and each row has Blur
  (`blurTrackedRegions` with the face blur row's mode and strength, the package default for an
  untouched slider) and Delete. An effect row whose package has a `point` parameter gets a "Follow
  tracked object" select (`attachTrackedRegion`); the Transform section of a single clip gets a
  Follow row (`FollowRow.tsx`, `followCandidates.ts`: the regions of video clips on other video
  tracks overlapping it in time) that calls `followTrackedRegion` with the playhead as the anchor.
- **Remove object** (F4.03, task 0940, design `object-removal.md` §7, `RemovalSection.tsx`, in Effects below the tracked
  objects): the tracked object, the size of the replaced area and the button, or a hint to track one first;
  progress and Cancel while it runs. Below, `ClipView.removals` with an eye that shows the object again or hides
  it (`showObjectRemoval`). `features/removal/objectRemoval.ts` holds the one running job, the chosen area and the
  toasts; `startRemovalSync` (from `App`) feeds the events. "Remove object…" in the clip menu brings the section into
  view (`uiStore.removalRequested`).
- **Upscale** (F4.05, task 0980, design `video-upscaling.md` §7, `UpscaleSection.tsx`, in Effects below *Remove
  object*, for clips of a video file and freeze frames of one, not looping stickers): the new size (`MediaView.upscale`),
  the button and a hint with the disk space, or the reason why it is off; progress, remaining time and Cancel while it
  runs. With a `ClipView.upscale` a row says *Enhanced* or *Original*, with the eye (`showUpscale`) and *Remove*
  (`removeUpscales`, all clips of the video); the button comes back only when it is not `complete`.
  `features/upscale/upscale.ts` holds the one running job and the toasts. `startUpscaleSync` (from `App`) feeds
  `jobProgress` and follows the job's state in `jobStore`: while it is not `running` the section says *Paused*, and that
  time does not count for the estimate, which is shown from 5 % on. "Upscale…" in the clip menu brings the section into
  view (`uiStore.upscaleRequested`).
- **Cutout** (F4.01, F4.02, task 0930, design `local-cutout.md` §7, `CutoutSection.tsx`, before Mask, for clips of
  video and photo files): *Remove background* (the `cutout` package, first in the stack; off keeps its settings),
  edge, feather, invert; for one clip the subject (people, or a tracked object of a video) with *Track object* and,
  for an object, the *Keep* / *Remove* brushes and *Clear marks*. Subject and state also show while another package
  with `EffectInfo.matte` uses the cutout. `features/cutout/cutoutStore.ts` mirrors `CutoutStates` (older revisions
  dropped) and holds the one running job, the open download question and the armed brush;
  `cutoutActions.ts` does an edit first and then `prepareCutouts`: `listCutoutModels`, `CutoutConsentDialog` when a
  model it needs is missing, `startCutout`. A no leaves the effect on and the state `missing`. `applyEffect` starts it
  for matte packages from the library, the inspector and a drop on the timeline. After a brush stroke nothing starts
  by itself: *Update cutout* does. `startCutoutSync` (from `App`) feeds the events, follows a job from before a webview
  reload, and puts the brush away on playback, on a selection change, when its object is gone and when another draw
  mode is turned on. Rows of tracked objects get *Cut out*, and *Delete* is disabled while a cutout of the open
  timeline shows the object. The export dialog names the clips that are not ready (`cutoutNotReady`), offers *Prepare
  cutouts* for the whole project with its progress, and checks again when the states change.
- **Retouch** (F4.07, F4.08, task 1040, design `face-retouch.md` §6, `RetouchSection.tsx`, after Cutout, for the same clips): a
  switch, sliders, *Reset* and *Apply to all* for each face package, makeup presets (`addEffect` with settings, one undo step), and
  *Body shape* with its box and *Follow tracked object*. `features/retouch/retouchStore.ts` mirrors `CutoutStates.faces` and
  the one running search; `retouchActions.ts` does an edit first and then `startFaceAnalysis` for clips without faces, also
  after `applyEffect` of a package with `EffectInfo.faces`. `startFaceSync` (from `App`) feeds it. `maskTarget` gives the
  preview the box of `body-reshape` when the clip has no mask. The export dialog offers *Find faces*.
- **Framing** (F3.34, F3.40, F3.41, task 0770, design `motion-analysis.md` §9, `FramingSection.tsx`, after
  Transform, for clips of a video file): *Stabilise* (Off / Light / Medium / Strong; a plain edit when
  `ClipView.motionCovered`, else a job; "Measure the whole clip" when the clip was made longer), *Auto
  reframe* (all selected video clips; for one clip a select offers its tracked objects) and *Scene cuts*
  (one clip). `features/framing/framingStore.ts` holds at most one running job of each kind, its progress and
  the toasts; `startFramingSync` (from `App`) feeds the events. The clip menu starts the reframe and the
  scene cuts directly.
- **Motion and noise** (F3.35-F3.37, F3.42, task 0780, design `retime-image-processing.md` §2,
  `MotionSection.tsx`, after Speed, for clips of a video file and freeze frames of one): *Between frames* (Off /
  Blend / Smooth), motion blur and noise reduction; plain `setClipProperty` edits. Freeze frames only have the last.
- **Canvas** (F1.76, `CanvasSection.tsx`): kind buttons Colour / Blur / Image (one
  `setCanvasBackground` commit each; switching starts from black, blur 50 % or the first image;
  Image is disabled without image media). Colour: a native `<input type="color">` driven by
  `colorGesture.ts` (`input` events are one gesture of updates, the native `change` event commits,
  losing focus with the gesture open commits its last value so it never blocks other edits,
  unmount cancels) plus a hex field (one commit). Blur: a `SliderField` gesture in percent. Image:
  a grid of the project's image media with posters (`Thumbnail`), one commit per pick.
- **Titles** (task 0510, design `text.md` §2; `applies`: `isText`). *Text* (`TextSection.tsx`,
  `single`): the content in a `<textarea>` bound to the same `setText` gesture as the docked editor
  (below). The style sections (`TextStyleSections.tsx`) edit every selected title with one
  `setTextStyle(clips, value, phase)` call: *Font* (`FontPicker`, size in canvas pixels of the
  canvas height, colour + opacity, Bold (weight 700/400) / Italic / Underline toggles, case select),
  *Paragraph* (alignment, letter spacing in % of the font size, line spacing ×, auto-wrap + width in
  % of the canvas width) and the switchable *Gradient*, *Stroke*, *Shadow*, *Background*, *Glow*
  (a check box; their fields show while it is on, values persist while off). Opacity is the alpha
  of the `Rgba8` colour; em lengths show as % of the font size. Sub-styles go whole: the primary
  (first selected, `primaryOf`) title's sub-style with the edited field changed (`subStyleValue`,
  `gradientValue` in `features/text/textStyle.ts`), so a mixed selection ends up equal. Sliders are
  gestures, toggles, selects and typed values one commit; `ColorField` (`fields.tsx`, shared with
  Canvas) is the native picker plus hex field. The slider limits mirror Rust's ranges
  (`TEXT_RANGES`); Rust validates.
- **Keyframes** (task 0520, design `effects.md` §2; `features/keyframes/` holds the pure logic
  and the actions, `inspector/animation.tsx` the inspector glue). `ClipInspector` provides an
  `AnimationContext`: the playhead (throttled by `createPlayheadThrottle`: once per animation frame
  paused or scrubbing, every 100 ms playing; not followed at all while nothing selected is
  animated, then only "is the playhead over a clip" re-renders) and the `evaluateClip` values of
  the animated clips (`createClipEvaluator`: one batch in flight, newest request waits; again after
  every revision). Keyframed properties show the evaluated values (`displayVisual`,
  `displayVolume`); the UI never interpolates. A diamond (`KeyframeButton`) beside position, scale,
  rotation, opacity, crop and volume shows `static` / `between` / `on` (`keyframeToggle`, matching
  the playhead to keyframes as Rust's `keyframe_time` does) and sends `toggleKeyframe` or
  `removeKeyframes`. Edits go through `propertySender`: `at` is the playhead when the edited
  property is keyframed on a target, else `null`; a keyframed property's fields are read-only while
  the playhead is outside an animated clip (the edit would fail). The *Keyframes* section
  (`oneGroup`, clips with `visual` or `audio`) has previous / next, add / remove at the playhead
  (`clipKeyframeToggle`: animated properties, or the transform / volume of a clip without
  animation), "Clear animation" (`clearAnimation` at the playhead) and the easing of the selected
  diamonds or else the keyframes at the playhead: preset buttons and `BezierEditor` (two control
  points, `x` clamped to 0..=1, `y` to the graph's −0.5..=1.5; a drag previews locally and sends one
  `setKeyframeEasing` on release, arrow keys one per step).
- Audio: `setClipProperty` volume / pan / fadeIn / fadeOut. Pan (F2.83) is a −100…100 slider with
  a ±3 detent at the centre, shown as "L40" / "C" / "R25" (`values.ts` `formatPan`/`parsePan`),
  not animatable; a double-click on the slider resets it to centre. Speed: `setClipSpeed` (slider, field, presets
  0.25/0.5/1/2/4), `setClipProperty(preservePitch)` on the clips with sound, `setClipReverse`, the
  resulting duration and "muted above 4×". The section has two tabs, Constant and Curve
  (F2.95, design `compound-group-speed-curves.md` §3): opening Curve only shows it, the first edit
  makes the curve; choosing Constant on a clip with a curve commits `setClipSpeed` at its average
  speed, so its length stays. `SPEED_CURVE_PRESETS` draws the preset buttons.
  `SpeedCurveEditor.tsx` (on `PointGraph.tsx`, shared with the colour curves of `CurvesGroup.tsx`,
  task 0760) is an SVG graph with one HTML `role="slider"` per point (focus, arrow
  keys, Shift for fine steps, Home / End, Delete); `speedCurve.ts` is the pure part (log axis,
  limits of `setSpeedCurve`, insert / move / remove). A drag is one gesture that sends the whole
  curve, measured from the press, in shares of the clip, so the changing duration does not move
  points. The playhead line follows `playheadStore` without rendering. With several clips the
  first curve shows, a note says when they differ, and an edit goes to all. Duration (images, colour, freeze): seconds field →
  `trimClip(end, start + value, commit)`.

**Preview area** (`features/preview/PreviewArea.tsx`): chooses `NativePreviewSlot`, `FramePreview` or
a message by `previewMode`. The native slot reports its rectangle in physical pixels from a
`ResizeObserver` (and on window resize, for DPR changes) and requests visibility; it is the **only**
place that calls `setPreviewVisible`. Dialogs and menus register with `usePreviewOccluder`, and the
preview is hidden while any is open, because a native child window always sits above the DOM
(ADR-0005). The transport bar's compare button and `\` (action `compare`, F2.37) toggle the
before/after split (`previewStore.setPreviewCompare` → fire-and-forget `setPreviewCompare`); it is
turned off when the project id changes and when the editor closes.

**Looks on the timeline** (task 0540): Filter and Adjust tiles of the library apply to the
selected clips on click (`applyLookPackage`: a filter replaces the clips' filter, `adjust` is only
added where missing) and drag with pointer events (`library/effectDragStore.ts`, like media drags:
WebView2 gives no HTML5 drop with native file drop on). The timeline registers a drop zone
(`dropLook` in `Timeline.tsx`): a clip under the pointer takes the look, empty lane space, the
space below the lanes or the ruler gets an adjustment clip (`addAdjustmentClip`) at that time on
the adjustment track under the pointer, or the first one with room, or a new one. The action
`add-adjustment-layer` (timeline toolbar, Insert menu, lane context menu) adds a neutral `adjust`
clip at the playhead the same way and selects it. The export dialog lists LUTs that a clip uses
and whose file is missing (`missingLutsInUse`) as a warning; they never block the export.

**Compound clips** (task 0640, F2.90, design `compound-group-speed-curves.md` §4). Which timeline is
open is Rust's: `ProjectView.openCompounds`, read through `stores/openTimeline.ts`. `openTimeline(path)`
sends `openCompound` and resolves once the project and playhead stores show the answer. The path can
change without the UI asking (undo, redo, history), so everything that depends on it follows
`projectStore`: `selectionStore` clears itself, `timelineViewStore` swaps scroll, zoom and in/out range
(a timeline opened for the first time is fitted), `CompoundBreadcrumb` lists the levels.
- *Edit* (`timeline/compounds.ts`): `combine` (Alt+G, sends the localised numbered name), `uncombine`
  (Alt+Shift+G) and `open-compound`, also in the clip menu; a double-click on a compound opens it, after
  the transition, volume point and volume line checks. What cannot be done is said in an info toast with
  the reason: main clips that are not neighbours, a retimed compound, freeze frame on a compound; after
  uncombining a compound with settings of its own, a toast says that they are gone.
- *Timeline*: colour token `--clip-compound`, dark bands at both ends, the layers sign before the name
  and a badge with the number of clips; no filmstrip or waveform.
- *Inspector*: transform with crop and fit (ratios of the canvas), looks, effects, audio, keyframes and
  speed work as on media clips; tracking and face blur need a media clip and stay hidden. With nothing
  selected, duration and track count are labelled as the compound's.
- *Export*: `openExportDialog` is the only way to the dialog and leaves the compound first, so range, cover
  and still times are main-timeline times. The caption and missing-LUT notices of the dialog count the
  main timeline only: what is inside compounds is not sent to the UI.

**Transitions on the timeline** (task 0550, F2.21-F2.27): video tracks draw a block over each
transition's window in the lower half of the two clips (the upper half stays for clip moves and
trims), the parts of the window without source media hatched (`missingBands`: the right clip
needs `handles.before >= floor(d/2)`, the left clip `handles.after >= ceil(d/2)`; the engine holds
the edge frame there), a missing package in the error colour, the selected cut outlined (a bare
cut as a bar). A click on a block, or a plain click on a trim zone next to a cut, selects the cut
(`setCutSelection`; a drag on that zone still trims); dragging a block edge is one
`setTransitionDuration` gesture of absolute durations symmetric around the cut (Rust clamps and
snaps). Delete on a selected cut removes its transition (`deleteRequest` kind `transition`;
Shift+Delete does nothing). Transition tiles in the library drag with pointer events like looks:
while dragging, the cut nearest the pointer on a video lane is highlighted, and a drop there sends
`setTransition([left], id, null)`; a click on a tile applies it to the selected cut. Actions in
`features/transitions/transitionActions.ts`.

**Transition inspector** (`inspector/TransitionSection.tsx`): with a cut selected the inspector
shows the transition (package name, missing and held-frame notes, duration in seconds as one
`setTransitionDuration` commit rounded to frames, parameters from `ParamInfo` via `paramWidget`
in `features/transitions/params.ts`: float / int sliders as gestures, toggle, native select for a
choice, colour field; Remove; *Apply to all cuts*) and the transition packages by category; a tile
puts that package on the cut or replaces it. *Apply to all cuts* sends one `setTransition` with
every left clip of the track's cuts (package and duration), then one `setTransitionParam` commit
per changed parameter, so with changed parameters it is more than one undo step.

**Titles: adding and the docked editor** (task 0510, `features/text/`; F2.01-F2.05):

| Module | Role |
|---|---|
| `addText.ts` | `addTextAtPlayhead` (`T`, Insert → Add text, the timeline toolbar's text button): `addClips([{ kind: "text", content: t.text.placeholder, style: null }], { kind: "overlay", at: playhead })`, then selects the clip and opens the dock with the text selected. `editTextClip` / `editSelectedText` open the dock on a title (double-click on the timeline or a preview layer, Enter) |
| `textEditStore.ts` | vanilla store: the title the dock edits (`clip`) and whether to select its text |
| `textGesture.ts` (pure, tested) | `createTextGesture`: one `setText` gesture per editing session (opens on the first input, `update` per frame via `beginGesture`, nothing sent while an IME composes, `commit` the last text, `cancel`); `clampTextLength` (UTF-8 bytes ≤ `MAX_TEXT_LEN`, on a character boundary); `firstLine` |
| `useTextEditor.ts` | the field's state: the typed draft while a gesture is open, the model's content otherwise (undo shows up); commits what is still typed on unmount |
| `TextEditDock.tsx` | the `<textarea>` in `PreviewArea` between the picture and the transport bar, so the native preview's slot shrinks (its `ResizeObserver` reports the new rect) and nothing covers it. Blur and Ctrl+Enter commit and close (switching apps commits but keeps it open), Escape cancels and closes, Enter is a line break, IME keys are left alone; global shortcuts ignore it (`isTextEntry`) |
| `fonts.ts`, `FontPicker.tsx` | `listFonts` cached in `useFontStore` (fetched again after an import); `groupFonts` (Bundled / Imported / System, every search word), `isMissingFont` (case-insensitive; the badge says the title renders with `DEFAULT_FONT_FAMILY`); the picker lists inline in the inspector (no popover over the preview), with *Import font…* (`importFontsDialog`, a toast with rejected files and reasons; the first imported family is applied as one `fontFamily` commit) |

`ipc/gesture.ts` ignores Escape while an IME composes. Timeline clips of a title show its first
line (`clipLabel` in `renderer.ts`).

**Advanced titles** (task 0590, design `text-advanced.md` §6; F2.14-F2.20):

| Module | Role |
|---|---|
| `FormatToolbar.tsx`, `richText.ts` (pure, tested) | the dock's rich-text toolbar (B / I / U, colour, A− / A+, Clear; Ctrl+B / I / U in the field). The textarea's UTF-16 selection becomes UTF-8 byte offsets (`selectionRange`); pressed / mixed states read the stored `spans` over the clip style (`spanStateIn`). A button commits the open `setText` gesture first, then sends one `setTextSpanStyle` commit; the colour picker is a gesture. Rust does all span arithmetic |
| `presets.ts` | `DEFAULT_TEXT_STYLE` / `DEFAULT_HIGHLIGHT` (re-exported by `captions/presets.ts`), the 15 bundled styles `TEXT_PRESETS` and the 13 templates `TEXT_TEMPLATES` (style, animation ids per slot, position). The data, with names and default texts in English and Polish, is `crates/app-core/src/text/library.json`, exported as the constants `TEXT_LIBRARY` and `DEFAULT_TEXT_STYLE` of `bindings.ts` (task 1006) |
| `textLibraryActions.ts` | a style tile: `setTextStyle(titles, { key: "preset" })` on the selected titles (one undo step) or `addTextAtPlayhead(style)`; a template tile: `addTextTemplate` at the playhead, then select it and open the dock |
| `textPresetStore.ts` | the user's text styles (`listTextPresets` once; save / delete replace the list with Rust's answer) |
| `sampleStyle.ts` | the CSS approximation of a `TextStyle` for the Library tiles |
| `library/TextLibrary.tsx` | the Library's UI-only Text tab (after the catalog kinds): Templates / Styles / My styles chips, filtered by the panel's search box on localised names; own styles delete after a confirm |
| `inspector/SaveTextStyleDialog.tsx` | Text section → *Save style…* (`saveTextPreset`, not undoable); Paragraph gets a *Curve* slider (`curve`, −100…100 %) |

Text-only animation packages (`EffectInfo.textOnly`, the reveals) are hidden in the inspector's
Animation pickers unless every selected clip is a title or caption, and a Library tile of one
applies only when a title is selected.

**Captions** (task 0710, `features/captions/`, design `captions.md` §2, §6; F3.01-F3.06):

| Module | Role |
|---|---|
| `captions.ts` (pure, tested) | caption tracks and rows in time order; `utf8Offset` (the DOM caret in UTF-16 → the UTF-8 byte `splitCaption` takes, never inside a surrogate pair); `canSplitAt`; `mergeTargets` (consecutive selected rows, or one row with the next) and `mergeForSelection`; `styleTargets` (batch styling: every clip of the caption track while *Apply to all* is on); `burnInSummary`; transcription defaults (`defaultMaxChars` 32 / 20 on a vertical canvas, `positionY`) |
| `presets.ts` (tested) | five caption presets as whole `TextStyle` values on bundled fonts (data and names from `TEXT_LIBRARY.captionStyles`, task 1006); `presetOf` recognises the preset a style is |
| `languages.ts` (tested) | the offered whisper codes, names from `Intl.DisplayNames` in the UI locale, the last used language in `localStorage` (`captions.language.v1`), `auto` → `language: null` |
| `captionStore.ts` | UI state: the dialog, the running transcription (`job`: stage, progress, cancelling), the panel's track, *Apply to all captions* (on by default), the caret of the focused caption field (for Edit → Split caption) |
| `captionActions.ts` | `startTranscription` (immediate errors back to the dialog; the end through `waitForJob` + the remembered `transcriptionReport`: a toast, the dialog closes and the panel opens on the new track; a cancel is silent), `cancelTranscription` (`cancelJob`), `importSubtitles` / `exportSubtitles` (the Rust file dialogs; toasts with counts and skipped lines), `splitCaption`, `mergeCaptions`, `deleteCaptions` (`deleteClips`, no ripple), `applyCaptionStyle` (one `setTextStyle` with `Style`) |
| `captionSync.ts` | `jobProgress` of the transcription and `transcriptionReport` into the above (started in `App`) |
| `progress.ts` (tested) | stage text, percent and the download as "x MB of y MB"; the status bar line; the model option text |
| `CaptionsPanel.tsx` | track picker, the track's position slider (`setClipProperty(positionY)` gesture over every caption), rows with start/end timecodes (`trimClip` commit), the text (`useTextEditor`, one `setText` entry), split at the caret (button or Ctrl+Shift+Enter), merge (button or Ctrl+M), delete (button or Delete); a split or merge waits for the blur's text commit. Click or Ctrl/Shift-click selects rows (the global selection, so the inspector follows) and seeks. Rows use `content-visibility: auto` instead of a virtualised list. `data-shortcut-scope`, so Delete acts on the rows |
| `TranscriptionDialog.tsx` | language, model (size, downloaded or partial, delete), style preset, characters per line, position, *Keep filler words* (Polish and English only); a consent step before a download; then stage, progress and Cancel. Closing keeps the job running (status bar) |

**Speech tools** (task 0720, design `speech-tools.md` §2, §7; F3.09-F3.12): `CaptionsPanel` switches between
**Lines** (`CaptionLines.tsx`, the rows above), **Transcript** and **Silences**. Rust finds and cuts; the
UI holds only what the user reviewed.

| Module | Role |
|---|---|
| `speechScope.ts`, `SpeechScopeFields.tsx` | the speech track and *Also cut the picture* (locked on when Rust says `forcesMain`), shared by both modes |
| `transcript.ts` (pure, tested), `TranscriptView.tsx` | the words of a caption track as text (UTF-8 word ranges to UTF-16), selection runs by mouse and keyboard, the spoken word while playing; Delete → `cutWords` |
| `FillerList.tsx` | `findFillerWords` in two groups, sounds checked and phrases not; removal is `cutWords` with `fillers` |
| `silenceStore.ts`, `SilencesView.tsx` | the analysis job, settings, found pauses and the ones the user keeps (matched by overlap, so a slider never re-checks one); `detectSilences` at most once per frame, late answers ignored; `stale` offers *Analyse again*, and undo brings the review back |
| `readAloud.ts`, `inspector/SpeechSection.tsx` | *Read aloud*: installed voices (UI language first), rate, the job; a hint where to add a voice when there is none |
| `stores/cutPreviewStore.ts`, `timeline/cutRanges.ts` | the checked spans, hatched across the timeline lanes while their panel is open |

**Beats** (task 0740, design `beats.md` §2, §7; F3.20, F3.21): `features/beats/beatStore.ts` holds the running
detection and how to cut (mode, every n-th beat, first beat; for the session) and shows the toasts;
`beatSync.ts` feeds it `jobProgress` and `beatDetectionReport` (started in `App`); `inspector/BeatsSection.tsx`
is the section for one clip with sound, revealed by *Beats…* in the clip menu.

**Auto** (task 0970, design `auto-highlights-edit.md` §8; F4.12, F4.13): the *Auto* tab, `features/auto/`, switches
between *Highlights* and *Auto edit* (`uiStore.autoMode`). `openAuto.ts` opens it from the clip menu and the media menu.

| Module | Role |
|---|---|
| `autoJob.ts`, `autoSync.ts` | one running job per slot: start, progress, cancel, failure toasts in the tab's own words; the events, and forgetting everything with another project (started in `App`) |
| `highlightStore.ts`, `HighlightsView.tsx` | the analysed clip, settings, found fragments, the unchecked ones and the clips made of them (looked up in the project, so an undo offers the fragments again); *Export…* sets the in/out range and opens the export dialog, not inside a compound clip |
| `autoEditStore.ts`, `AutoEditView.tsx` | the media and song, settings, the planned edit as a storyboard; *Create edit* only while the plan on screen belongs to the current settings, which are sent as they are |
| `playRange.ts` | plays a part of the timeline or of a media item and pauses on the first tick at its end |

Both queries (`findHighlights`, `planAutoEdit`) are `coalesced` and asked again on every project change while the
view shows; `stale` greys the list out until an undo or *Analyse again*.

**Sync by audio** (task 0810, design `audio-sync.md`; F3.58): `features/audio-sync/audioSync.ts` decides when
the action `sync-by-audio` (both Clip menus) is enabled, starts the job, keeps its `audioSyncReport`
(listened to from `App`) and shows the toast. Progress and cancel are in the job list.

**Versions and archive** (task 0800, design `versions-archive.md`; F3.59, F3.60):
`features/project/VersionsDialog.tsx` (File menu, mounted in `App`) lists, keeps, restores and deletes
versions through `versions.ts`; `archive.ts` picks the folder, starts the job and shows its toast
(`startArchiveSync` in `App`).

`ipc/projectQuery.ts` asks Rust again when the project changes (`useProjectQuery`) and merges calls into
one per frame (`coalesced`).

Elsewhere: the inspector's `CaptionStyleSection` (*Apply to all* switch, preset row) and
`HighlightSection` (`TextStyleValue` `highlight`: switch, word colour, box and its colour; a hint
without word timings); every text style section sends `styleTargets` ids. Caption tracks have their
own header icon and clip colour (`--clip-caption`), hide and lock flags, and SRT/TXT export in the
track menu. Actions: AI → Auto captions…, Clip → Merge captions (Ctrl+M), Split caption at the cursor
(Ctrl+Shift+Enter, handled by the field while typing); File → Import subtitles…, Export subtitles…
(SRT of the panel's track). The export dialog shows a read-only "Captions: burned in (N) / hidden"
line for video.

**Direct manipulation in the preview** (task 0360, `preview-manipulation.md`; F1.64-F1.66).
`pointer.ts` handles DOM pointer events on the picture element. On macOS they come from the webview
(the native view's `hitTest:` returns nil). On Windows the native window takes the mouse and the
shell emits `preview-pointer`; `nativeInput.ts` re-dispatches each one as an untrusted DOM event on
the preview slot and mirrors the picture element's CSS cursor to `setPreviewCursor` (ADR-0005
amendment 2026-12-15, `preview-manipulation.md` §6.1). The engine draws the outlines, handles and
guides, nothing is drawn in the DOM.

| Module | Role |
|---|---|
| `manipulate.ts` (pure, tested) | `normalizeLayout` (drops non-finite points), `toWindow` (client → preview-window px: `(client − area) × dpr`), `hitLayer` (point in the convex quad, either winding; a selected layer under the pointer wins, else the top-most), `hitHandle` (rotation handle, then nearest corner, within 8 CSS px; never on a locked layer), `cornerCursor` (by the on-screen diagonal), the drag values (below) and move snapping |
| `pointer.ts` | `attachPreviewPointer(element, deps)`: the state machine below, Ctrl+wheel zoom and panning; stores and IPC come in as `PreviewPointerDeps` (`appPointerDeps` in the app, fakes in tests). `PreviewArea`'s `usePreviewPointer` attaches it to the picture element |
| `nativeInput.ts` | Windows, `native` mode: `preview-pointer` → `pointerdown/move/up/cancel` (`pointerId` 1, mouse), `wheel`, `dblclick` on the slot, client position `(round(slot.left × dpr) + x) / dpr`; blurs the focused element on `down`; a `MutationObserver` maps `style.cursor` to `PreviewCursor`. `pointer.ts` sets DOM pointer capture for trusted events only |
| `overlaySync.ts` | `startPreviewSync()` (from `App`): `previewLayout` → `previewStore.layout`, `getPreviewLayout` once unless an event came first; `setPreviewOverlay({ selected, guides, pixelRatio, canvasGuides, mask, region, faces, cutout })` at start-up, on every selection change, on a `devicePixelRatio` change (window `resize`) and, through `setPreviewGuides`, on a guide change at most once per animation frame. `region` (task 0766, `regionTarget`) is the armed clip with the box being drawn (resent at most once per animation frame while dragging) or the selected tracked object's clip and id; `cutout` (task 0930, `cutoutTarget`) is the brush's clip, stroke and kind, and `region` is then `null` |

**Track object draw mode** (task 0766). While `objectTracking.drawing` is set, `pointer.ts` shows a
crosshair; a press (paused only; while playing it pauses) on the picture needs
`PreviewLayout.region` for the armed clip, a drag past `DRAG_THRESHOLD` turns the pointer into a
source-UV box (`features/tracking/regionDraw.ts`: `uvAt` through the published mapping, clamped to
the picture, Shift = square in source pixels) sent as the overlay draft, and the release starts
tracking when the box is at least 2 % per side; a smaller box or a plain click keeps the mode
armed. No selection change and no gesture; Escape leaves the mode.

**Cutout brush** (task 0930). While `cutoutStore.brush` is set, a press on the picture starts a stroke in the same
source mapping (`PreviewLayout.region`, which the engine fills for `PreviewOverlay.cutout`), with a point every 2 CSS px,
sent as the overlay's `draft` once per animation frame. The release sends at most 8 points evenly along it
(`features/cutout/strokePoints.ts`) as `addCutoutMarks` with the time of the pressed frame; a click gives one. The brush
stays on until Escape. A stroke whose brush went away meanwhile does not count.

Drag values, all from the press-time layout and the start values, so every update is absolute
(ADR-0006). Start values are the model's (`clip.visual.*.value`) for static properties; a keyframed
position / scale / rotation starts from `evaluateClip` at the playhead (requested on the press,
cached per clip, playhead and revision; until it answers the press stays `pressed` and the next
move retries, never starting from the static value). Sends go like the inspector's: `at` is the
playhead for a keyframed property (the keyframe there is written or added), else `null`:

- move: `position = start + (dx / canvasRect.width, dy / canvasRect.height)`; Shift keeps the larger
  axis only. Unless Alt is held, the dragged layer's press-time bounding box (left / centre / right,
  top / middle / bottom) snaps per axis to the closest target within 6 CSS px: the canvas edges and
  centre lines and every other layer's box. The touched targets go to the engine as guides in canvas
  pixels; guides clear when the drag ends;
- corner: uniform `scale = start × |p − pivot| / |p0 − pivot|`, the factor clamped so both axes stay
  within `CLIP_SCALE_MIN..=CLIP_SCALE_MAX` (signs kept); Shift scales each axis along the layer's own
  axes (`unit(c1 − c0)`, `unit(c3 − c0)`), so it works rotated and flipped, and a drag through the
  pivot stops at the minimum (never flips);
- rotation handle: `rotation = start + unwrapped(angle(p − pivot) − angle(p0 − pivot))`, clockwise
  on screen like the model, continuing past ±180°; Shift rounds the result to 15°.

```mermaid
stateDiagram-v2
  [*] --> idle
  idle --> idle: press while playing (pausePlayback only) / press on no layer at fit (clear selection)
  idle --> pressed: press on a layer or handle (selects it with its linked and grouped clips unless already selected)
  idle --> pan: press on no layer when zoomed, or middle button when zoomed
  pressed --> drag: past DRAG_THRESHOLD (not on a locked layer: cursor not-allowed)
  pressed --> idle: release
  drag --> idle: release (commit)
  drag --> done: Escape / blur (cancel)
  drag --> idle: lost capture / pointercancel (cancel)
  done --> idle: release
  pan --> idle: release
```

- One drag is one `setClipProperty([clip], position | scale | rotation, phase)` gesture through
  `beginGesture`: `update` at most once per frame (an unchanged value is not sent again), `commit`
  on release (history label `setClipProperty`); a click that only selects records nothing.
- Escape is handled in a window capture-phase listener before the gesture's own and the shortcut
  registry: the drag is cancelled, the event `defaultPrevented`, so full screen and the selection
  stay. Ctrl+wheel is ignored while a layer is pressed or dragged.
- Cursors on hover (paused): `move` over an unlocked layer, `nwse-resize` / `nesw-resize` on corners,
  an inline-SVG rotate cursor (fallback `grab`) on the rotation handle, `grab` / `grabbing` for the
  zoomed pan.
- A double-click on a layer (paused) calls `deps.editText`, which opens the docked editor when the
  clip is a title.
- The layout is in window pixels for the current zoom, pan and full screen, so these need nothing
  special. A source preview has no layers; nothing is selectable there.

**Project dialogs** (`features/project/`): `fileActions` owns New / Open / Save / Save As / Home and
the unsaved-changes prompt; a second file action while one runs is ignored. `useWindowTitle` keeps the
native title at `*<name> - Cutframe` while dirty, `<name> - Cutframe` when clean, and plain `Cutframe`
on the home screen. `RecoveryDialog` lists orphans and restores or discards them.

**Preferences** (`features/preferences/`): autosave interval, image and freeze-frame duration, default transition duration,
language, cache folder, cache size and Clear cache. The draft is validated by Rust; the applied value
comes back from `set_preferences`.

**Home** (`features/home/`): recent project cards with a cover, rename, duplicate, reveal, delete
(Recycle Bin) and remove-from-list; each is a guarded Rust command ([04](04-persistence-and-lifecycle.md)
§7).

## 9. Text and errors

- `ui/src/i18n/en.ts` is the source table and `pl.ts` the Polish one. Both have the type
  `Translations` (`types.ts`: the English shape with strings widened), so a missing or extra key is
  a type error, and `index.test.ts` compares the key sets. `t` is a plain object, so a typo is a type
  error too. Polish counts use `count(n, one, few, many)` (`Intl.PluralRules("pl")`).
- The locale is fixed for the session when `i18n/index.ts` loads: the `cutframe.uiLanguage` copy
  of the `language` preference in `localStorage` (default `system`) resolved against
  `navigator.languages`. `setLocale` (startup and every Save) updates the copy and reports whether
  a restart is needed; the action registry builds its labels at module load, so switching tables
  live would mix languages.
- Backend **keys** are looked up at runtime with `historyLabelText`, `errorKindText`,
  `mediaErrorText`, `jobStageText`. An unknown key falls back to a generic string instead of showing
  the raw key, so an older UI build cannot display `addTrack`.
- Adding a new backend key means adding a translation in the same change; a missing one is a bug, not
  a crash.
- **Default names** Rust stores (`Untitled project`, track names `Video 1`, `Audio 2`, `Text 1`,
  `Captions 1`, `Adjustment 1`) stay English in the project file, so a file reads the same in every
  UI language. `lib/defaultNames.ts` shows them translated (`t.defaultNames`) wherever a project or
  track name is displayed or proposed (top bar, window title, inspector name field, unsaved prompt,
  Save As and export file names, track headers); a name the user typed is shown as stored.
- `describeError` is the only user-facing error text; diagnostics stay in the console (and Rust
  writes every failed command with its kind and message to the log file).
- **Toasts** (`features/notifications/Toaster.tsx`, F0.08): non-blocking, stacked bottom-right above
  the status bar (the timeline/inspector corner, never over the native preview in the default
  layout, so no occluder). Info and success go after 4 s, errors and toasts with an exported
  file's or the frame rate buttons after 10 s; hover or focus keeps one. `errorToast` builds the toast for a failure: the kind's text, and for a failure Rust logged
  (any `IpcError` except the self-explaining `invalidEdit`, `overlap`, `trackLocked`,
  `mediaTooShort`, `cancelled`) "Details are in the log file." with an **Open logs** button.
- **Frame rate of the footage** (F0.18a, `features/project/frameRateNotice.ts`): `projectSync` turns `frame-rate-notice` into
  toasts: the rate the project took, and/or *Use 25 fps* (`setProjectSettings`, nothing once another project is
  open) / *Keep 30 fps*. `ProjectView.frameRateMismatch` shows a line in *Project settings* whose button only selects
  the rate in the form; the export dialog lists `frameRateDiffers` as a warning.
- **Error dialog** (`features/notifications/ErrorDialog.tsx`) for failures that leave a decision:
  `fileActions` routes a failed **open** (File → Open, a recent project, a double-clicked file) and a
  failed **save** (Save, Save As, the save inside the unsaved-changes prompt) to it; a failed save
  offers Save As…. A failed file picker, New project or close stays a toast.
- **Help** menu: Check for updates…, Open logs folder (`openLogsFolder` → toast on `unavailable`/`io`) and About.
  `AboutDialog` (`features/about/`) shows `getAboutInfo` and the licences from
  `src/generated/licenses.json` (made by `pnpm gen:licenses`, gitignored), loaded through
  `import.meta.glob` so it is its own chunk and a missing file still builds; the package list is
  searchable and paged (50 rows), and a licence text renders only when its row is expanded. URLs are
  shown as text with a copy button: the webview has no permission to open external links.
- **Updates** (`features/updater/`, F0.12): `App` calls `checkForUpdate` once after `started` (a
  failure only reaches the console); Help → Check for updates… shows "You're up to date" or the
  failure as a toast. A found release shows `UpdatePrompt`, a non-modal card at the bottom of the
  toast stack (no preview occluder): version, expandable release notes, Update / Later. Update calls
  `installUpdate`; `update-progress` (subscribed by `startUpdateSync`) drives a progress bar (percent
  with a total, bytes without), then **Restart to update** runs `fileActions.replaceGuarded` (the
  unsaved-changes prompt) around `restartApp`. `failed` shows the reason and Retry. Later hides the
  card; `ready`, `failed` or another check bring it back, and a check during a download keeps it.

## 10. Tests

Vitest (`ui/`), colocated `*.test.ts(x)`:

- pure modules are tested directly: geometry, hit testing, selection, snapping, drag planning, drop,
  gap, navigation, zoom math, filmstrip/waveform mapping, the product cache, browse, skim, waveform drawing, import summaries, relink, layout storage, shortcuts, actions, preview manipulation (`manipulate.ts`), the preview pointer state machine (`pointer.ts`, with fake deps), the overlay sync and the title
  logic (`textGesture`, `fonts`, `textStyle`, `addText`) and the caption logic (`captions`, `presets`,
  `languages`, `progress`);
- components are tested with Testing Library: `MediaBin`, `HomeScreen`, `PreviewArea`, the inspector
  sections (shell, Transform, Canvas, Audio, Speed, Duration, the title sections in
  `TextInspector.test.tsx`, the caption sections in `CaptionInspector.test.tsx`), `TextEditDock`,
  `CaptionsPanel`, `TranscriptionDialog` (with `finishTranscription`), the dialogs,
  `StatusBar`, `MainMenu`, `HistoryPanel`, `Toaster`, `ErrorDialog`, `CrashScreen`, `AboutDialog`; the
  toast queue, error-toast mapping and licence search/paging are pure and tested directly;
- interactions use `@testing-library/user-event` and its assertions come from
  `@testing-library/jest-dom` (imported in `src/test/setup.ts`), so a test reads
  `await userEvent.click(...)` and `expect(x).toBeInTheDocument()`;
- `bindings.ts` mocks (`commands.*.mock`) come from tauri-specta's `.mocks()`; no test invents a Rust
  type.

**E2E hooks** (task 0490, design [e2e-testing](../design/e2e-testing.md) §4). Every
`@tauri-apps/plugin-dialog` call goes through `lib/dialogs.ts` (`openDialog`, `saveDialog`,
`askDialog`, `confirmDialog`, `messageDialog`; ESLint's `no-restricted-imports` keeps the plugin out
of other modules). A `VITE_E2E=1` build loads `src/e2e/hooks.ts` from `main.tsx` and sets
`window.__cutframeE2E`: the dialog answer queue the wrappers take from before opening a native
dialog (also used by `importFromDialog` in place of Rust's `importMediaDialog`), read-only timeline
geometry in client px (`e2e/timelineGeometry.ts`, built on `features/timeline/geometry.ts` and the
`timeline-canvas` element; `hitTest` agrees with it in its test), the `projectStore` snapshot,
the playhead and the paused preview's layout (`preview()`: canvas rectangle and the tracking
box's source-UV mapping in preview-window px, with `devicePixelRatio`) and the render cache strip
(`renderCache()`: project revision, `stale`, ranges with their states). A normal build folds the `VITE_E2E` checks away and contains none of it. Controls the
specs use carry `data-testid`s (`action-<id>` for action buttons, `menu-<menu>` and
`menu-item-<id>` for the main menu, `home-*`, `media-*`, `relink-*`, `inspector-*`, `export-*`,
`preferences-*`, `unsaved-*`). The specs live in `e2e/` and drive the app over CDP.

`pnpm check` runs typecheck, ESLint, Prettier check, Vitest and a production build
([00](00-repository-and-stack.md) §9). `pnpm --dir ui test:coverage` adds a v8 coverage report in
`ui/coverage/` (not committed).

## 11. Adding UI

1. If it needs a new command or event, the backend defines it and regenerates `bindings.ts` first
   ([05](05-ipc-contract.md) §9). Never hand-write the type.
2. Put deciding logic in a pure module with tests; keep the component about wiring.
3. Add a user command to `ACTIONS` once, then reference its id from `MENUS`; the shortcut reference
   and tooltips follow automatically.
4. Model changes go through a command; the UI never edits `projectStore.state`.
5. New visible strings go in `i18n/en.ts` and `i18n/pl.ts` (the typecheck fails otherwise); new backend
   keys get a translation in both in the same change.
6. Anything that can cover the preview area registers a preview occluder.
7. Run `pnpm check` before committing.

## Links

- [ADR-0005 — Preview presentation per platform](../adr/0005-preview-presentation-per-platform.md):
  native window, occluders
- [ADR-0006 — Edit transactions](../adr/0006-edit-transactions.md): the gesture contract
- [timeline-editing design](../design/timeline-editing.md) §8, §12: gestures and the canvas
- [home-screen design](../design/home-screen.md), [preferences design](../design/preferences.md)
- [03 — Edit model](03-edit-model.md), [05 — IPC contract](05-ipc-contract.md),
  [07 — Preview and render](07-preview-and-render.md)
- [diagrams/030 — Command and gesture](diagrams/030-command-and-gesture.md)
