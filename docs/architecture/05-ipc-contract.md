# 05 — IPC contract

> **Audience:** `frontend` first, `backend` second. The complete surface between the webview and Rust:
> how it is generated, every command and event, the shape of state and errors, and the rules that
> keep the two sides from drifting apart.

---

## 1. One generated contract

`src-tauri/src/lib.rs:51` defines `ipc_builder()`. It is the only place the surface is declared:

```rust
Builder::<tauri::Wry>::new()
    .commands(collect_commands![ commands::get_project, … ])
    .events(collect_events![ ProjectChanged, QuitRequested, … ])
    .constant("PROJECT_FILE_EXTENSION", app_core::PROJECT_FILE_EXTENSION)
    .constant("MEDIA_EXTENSIONS", engine::media::MEDIA_EXTENSIONS)
    .constant("MAX_IMPORT_FILES", import::MAX_IMPORT_FILES)
    .constant("FILMSTRIP_FRAME_HEIGHT", …)
    .constant("WAVEFORM_BUCKETS_PER_SECOND", …)
    .constant("POSTER_LONG_SIDE", …)
    .constant("SPEED_CURVE_PRESETS", …)         // { preset, points }[], in UI order
    .constant("DEFAULT_TEXT_STYLE", …)          // TextStyle::default()
    .constant("TEXT_LIBRARY", …)                // { styles, captionStyles, templates }: the bundled text looks (task 1006)
    .constant("EQUALIZER_PRESETS", …)           // and COMPRESSOR_PRESETS: { id, settings }[], in UI order (task 1007)
    .constant("CLIP_SCALE_MIN", …)              // and CLIP_SCALE_MAX, CLIP_CROP_MIN_VISIBLE, PREVIEW_ZOOM_*
    .typ::<app_core::EditPhase>()
    .dangerously_cast_bigints_to_number()
    .mocks()
```

- `#[tauri::command]` + `#[specta::specta]` on a function is enough for the builder to see it.
- `export_bindings()` writes `ui/src/bindings.ts`; a test (`export_typescript_bindings`) regenerates it
  and CI fails on a diff. `pnpm bindings` runs the same thing.
- `dangerously_cast_bigints_to_number` maps `i64`/`u64` to `number`. That is safe only because every
  value that crosses IPC is bounded by `MAX_IPC_FLICKS = 2^53` ([02](02-domain-model.md) §4) or is
  the `revision` counter; `CacheInfo.sizeBytes` is a **string** for exactly this reason.
- `.mocks()` generates `commands.*.mock(...)` for Vitest and Storybook; the UI never calls a mock in
  production code.

`ui/src/bindings.ts` is generated — never hand-edit it and never hand-write a TS type for a Rust
command (CLAUDE.md quality gate).

```mermaid
flowchart LR
  rust["src-tauri: #[tauri::command] + specta::Type"] --> builder["ipc_builder()"]
  builder --> bindings["ui/src/bindings.ts (generated)"]
  builder --> app["tauri::Builder at runtime"]
  bindings --> ui["React: commands.* and events.*"]
  app --> ui
```

## 2. Call shape

```ts
import { commands } from "@/bindings";

const ids = await commands.addClips(sources, { kind: "append" });
```

- Arguments are **camelCase** and positional in the order of the Rust parameters (after `app` and
  `state`, which are injected by Tauri and never appear in TS).
- Tagged unions serialize as `{ kind: "…", … }` (`Placement`, `TrackTarget`, `ClipSource`,
  `MediaFileOutcome`, `IpcError`, …); plain enums as lowerCamelCase strings (`"video"`,
  `"probing"`, `"invalidEdit"`).
- A fallible command returns `Promise<T>` and rejects with an `IpcError`; an infallible one
  (`getProject`, `getAppInfo`, `getAboutInfo`, `getPreferences`, `takeLaunchPath`, `setPreviewRect`,
  `setPreviewVisible`) returns `Promise<T>` directly.
- Time is always `number` flicks. Never send seconds; never round to frames in TS.

## 3. Project state, revision and dirty

`get_project` returns `ProjectState`; every change afterwards arrives as the `project-changed` event
with the same shape. The UI stores the newest one by `revision`.

| Field | Type | Meaning |
|---|---|---|
| `revision` | `u64` | Bumped whenever something the UI can see changed: an edit, a gesture step, a history jump, a media-status change, a save, a replaced document. Events may arrive out of order, so the UI ignores a state whose revision is not newer |
| `project` | `ProjectView` | The derived view ([§7](#7-view-types)) |
| `history` | `HistoryState` | `canUndo`, `canRedo`, `undoLabel`, `redoLabel`, `entries` (`{ label }[]`), `current` (index into `entries`) |
| `filePath` | `string?` | Absolute path of the open project file; `null` for an untitled project |
| `dirty` | `bool` | Unsaved changes ([03](03-edit-model.md) §5) |

A command that changes nothing (`undo` with an empty history, a rejected edit) returns normally and
**emits no event**; the UI's state stays valid. The event is emitted after the document lock is
released, and `edit` only publishes when the closure reports a change (`state.rs:385`).

## 4. Commands

### 4.1 Timeline editing

| Command | Arguments | Returns | Notes |
|---|---|---|---|
| `getProject` | — | `ProjectState` | Once at start-up |
| `addTrack` | `kind`, `index?: number` | `TrackId` | `index` clamped into the kind's section |
| `addClips` | `sources: NewClipSource[]`, `placement: Placement` | `ClipId[]` | One undo step (`addText` when every source is `{ kind: "text", content, style \| null }`); ids in source order; `placement` `{ kind: "overlay", at }` puts clips on the topmost free unlocked overlay track of their kind (titles: text tracks) or a new top track. The first video on the empty timeline of a new project can set the frame rate in the same step (task 1003): `frame-rate-notice` with `matched` |
| `moveClips` | `clips`, `anchor`, `start`, `track: TrackTarget`, `phase: EditPhase` | — | Gesture; absolute start |
| `trimClip` | `clip`, `edge: "start" \| "end"`, `time`, `ripple: bool`, `phase` | — | Gesture; clamped, never rejected; `ripple` moves the later clips on the track |
| `splitClips` | `clips`, `at` | `ClipId[]` | Right halves, in track order |
| `deleteClips` | `clips`, `ripple: bool` | — | `ripple` = Shift+Delete |
| `deleteGap` | `track`, `at` | — | Closes the gap containing `at` |
| `trimToPlayhead` | `clips`, `at`, `side: "left" \| "right"` | — | Q / W |
| `setMagnetic` | `on: bool` | — | On repacks the main track |
| `copyClips` | `clips` | — | Clipboard only; not an edit, no event |
| `cutClips` | `clips` | — | Copy + delete as one entry |
| `pasteClips` | `at` | `ClipId[]` | |
| `duplicateClips` | `clips` | `ClipId[]` | Paste after the selection |
| `groupClips` | `clips` | — | Task 0640 (F2.91); any tracks, linked and grouped companions join, so groups merge; fewer than two clips: `invalidEdit` |
| `ungroupClips` | `clips` | — | Dissolves the whole group of every listed clip; none grouped: `invalidEdit` |
| `combineClips` | `clips`, `name` | `ClipId` | Task 0640 (F2.90); one compound clip in their place, linked and grouped companions join; the UI sends the localised name |
| `uncombineClip` | `clip` | `ClipId[]` | The clips the compound shows go back to the timeline; its own transform, effects, volume and markers are dropped; a compound with a speed, a curve or reverse: `invalidEdit` |
| `openCompound` | `path: ClipId[]` | — | Absolute path from the main timeline, `[]` = back. Not a history entry; pauses and maps the playhead. A bad path or an open gesture: `invalidEdit`. The path that is open already: no event |
| `addMarker` | `target: MarkerTarget`, `time`, `label: string`, `color: Rgba8` | `MarkerId` | F2.88/F2.89; `target` is `{ kind: "project" }` or `{ kind: "clip", clip }`; sorted insert |
| `removeMarker` | `target`, `marker` | — | |
| `updateMarker` | `target`, `marker`, `time?`, `label?`, `color?` | — | `None`/omitted leaves a field alone; moving keeps the list sorted |
| `setClipDuration` | `clip`, `duration` | — | F2.94; end-edge trim with ripple; `invalidEdit` for a non-positive or out-of-timeline length |
| `renameClip` | `clip`, `name` | — | F2.92; trimmed, non-empty |
| `setClipColor` | `clip`, `color: Rgba8 \| null` | — | `null` clears the label; no event when unchanged |
| `copyClipAttributes` | `clip` | — | F2.96; attribute clipboard only, not an edit, no event |
| `pasteClipAttributes` | `clips` | — | One `Batch` per paste, fitted per target; `invalidEdit` when the clipboard is empty |
| `setClipProperty` | `clips`, `value: PropertyValue`, `at: Time \| null`, `phase` | — | Task 0520 `at`: the playhead; a keyframed property gets the keyframe at `at` (frame-snapped) written or created, field values edit the value evaluated there; static and non-animatable properties ignore it; `invalidEdit` when `at` is outside a clip whose property is keyframed. Gesture for sliders; scale axes clamped by the UI to `CLIP_SCALE_MIN..=CLIP_SCALE_MAX` (0.01–100) in size. Field values (`positionX`/`Y`, `scaleX`/`Y`, `scaleXKeepRatio`/`scaleYKeepRatio`, `rotateBy`, `cropLeft`/`Top`/`Right`/`Bottom`, `flipHorizontal`/`Vertical`) change one field of each clip's own value; crop edges clamp per clip to leave `CLIP_CROP_MIN_VISIBLE`; any clip out of range fails the whole edit. Task 0610: `{ property: "pan", value }` (-1..=1, rejected outside, not animatable) on clips with sound; task 0611: `{ property: "channels", value: ChannelMode }` (`stereo`/`left`/`right`/`mono`/`swap`, not animatable) on clips with sound |
| `setSpeedCurve` | `clips`, `curve: SpeedCurveChoice`, `phase` | — | Task 0640 (F2.95). `{ kind: "preset", preset }` or `{ kind: "custom", points: { x, speed }[] }`: 2 to 16 points, `x` from 0 to 10 000 over the clip in steps of at least 100, speed 10 to 1000 percent. Same targets, ripple and errors as `setClipSpeed`, which removes the curve; invalid points: `invalidEdit`. Gesture: send the whole curve in every call |
| `resetClipProperties` | `clips`, `properties: ClipPropertyKey[] \| null` | — | Task 0350; `null` = every property, incl. `preservePitch`, `pan` and `channels`; one undo step |
| `toggleKeyframe` | `targets: AnimRef[]`, `at` | — | Task 0520; `AnimRef = { clip, target: { kind: "clip", property: ClipPropertyKey } \| { kind: "effect", effect: EffectInstanceId, param } }` (`position`, `scale`, `rotation`, `opacity`, `crop`, `volume`; task 0540: an effect instance's `mix` on packages with an intensity, or any animatable parameter); removes the keyframe at the frame-snapped `at` or adds one with the value shown there (an unstored effect parameter starts from its default); one undo step; `invalidEdit` for a non-animatable property or `at` outside a clip |
| `moveKeyframes` | `keys: KeyframeRef[]`, `offset`, `phase` | — | Task 0520; `KeyframeRef = { clip, target, time }` (clip-local, as before the drag); gesture with the absolute offset, rounded to frames, clamped per clip; `invalidEdit` on a collision or an unknown keyframe |
| `setVolumeKeyframe` | `clip`, `key`, `time`, `value: number`, `phase` | — | Task 0610 (F2.80); drags the volume keyframe at clip-local `key` to clip-local `time` (rounded to a timeline frame, clamped into the clip) with `value` 0..=4 in one gesture, easing kept; history label `moveKeyframes`; `invalidEdit` for an unknown keyframe, a collision or a value out of range, `trackLocked` |
| `setKeyframeEasing` | `keys`, `easing: Easing` | — | Task 0520; `"linear" \| "easeIn" \| "easeOut" \| "easeInOut" \| "hold" \| { bezier: { x1, y1, x2, y2 } }` (`x` 0..=1, `y` -1..=2) |
| `removeKeyframes` | `keys` | — | Task 0520; a property losing its last keyframe keeps the earliest removed value |
| `clearAnimation` | `targets`, `at` | — | Task 0520; "Remove animation": static value = value at `at` (clamped into the clip) |
| `setClipAnimation` | `clips`, `slot: AnimationSlot`, `effect: EffectId \| null`, `duration: Time \| null` | — | Task 0580; `slot` is `in` / `out` / `combo`, `effect` a package to apply or `null` to clear; `duration` `null` uses the package's `defaultDurationMs`; either way rounded to the nearest project frame (at least one, a shorter clip is allowed). A combo replaces in and out, and setting in or out replaces a combo (one undo step). `invalidEdit` for an unknown package, a non-animation package or a package that does not fill the slot. A text-only package (with `animation.reveal`, task 0590) applies to the listed text clips only; `invalidEdit` when none is a text clip |
| `setClipAnimationDuration` | `clips`, `slot`, `duration`, `phase` | — | Task 0580; absolute length of an already set slot, snapped to frames; a gesture for the duration field; `invalidEdit` when no listed clip has the slot |
| `setTransition` | `clips`, `effect: EffectId \| null`, `duration: Time \| null`, `params: {[key]: ParamValue} \| null` | — | Task 0550; sets, replaces (keeping the duration unless given, and the params for the same package unless `params` is given: then they are replaced, checked against the manifest and stored without defaults; `params` without `effect` is `invalidEdit`) or, with `null`, removes the transition on the cut after each listed clip; "apply to all cuts" passes every clip of the track with the source's duration and params (one history entry). Duration `null` = the replaced one or the package's `defaultDurationMs`; rounded to frames (at least `MIN_TRANSITION_FRAMES`), clamped so no other transition changes. Clips without an adjacent next clip on a video track are skipped; `invalidEdit` when none applies, for an unknown or non-transition package |
| `setTransitionDuration` | `clip`, `duration`, `phase` | — | Task 0550; absolute, snapped and clamped like `setTransition`; a gesture for the edge drag; `invalidEdit` when the clip has no transition |
| `setTransitionParam` | `clips`, `param`, `value: ParamValue`, `phase` | — | Task 0550; sparse (the default removes the entry), not animatable; a gesture for sliders; `invalidEdit` for a missing package, an unknown parameter or a value of the wrong type or range; clips without a transition are skipped |
| `evaluateClip` | `clip`, `at` | `ClipValues` | Task 0520; `{ visual: VisualValues \| null, volume: number \| null, effects: EffectValues[] }` at the frame of `at`, clamped as rendered (task 0540: `effects` is `{ effect, mix, params }` per instance, every parameter with defaults filled in); reads the published snapshot (no document lock); call at most once per animation frame while scrubbing, ~10 Hz while playing |
| `setCanvasBackground` | `background: CanvasBackground`, `phase` | — | Task 0350; gesture for the blur slider and colour picker; `invalidEdit` for blur outside 0..=1 or non-image media |
| `setText` | `clip`, `content`, `phase` | — | Task 0510; gesture (`update` per frame while typing, `commit` on blur/Ctrl+Enter = one `setText` entry); equal content records nothing; `invalidEdit` for a non-text clip or over `MAX_TEXT_LEN` bytes |
| `setTextStyle` | `clips`, `value: TextStyleValue`, `phase` | — | Task 0510; `{ key, value }` with one key per style field (`fontFamily` keeps weight/italic) or `style` (the whole `TextStyle`); `curve` (`-1..=1`, task 0590); `preset` (a whole `TextStyle` that keeps the clip's karaoke `highlight`, task 0590); sub-styles (`fill`, `stroke`, `shadow`, `background`, `glow`) are set whole; non-text clips skipped; `invalidEdit` when no text clip is listed or a value is out of range |
| `setTextSpanStyle` | `clip`, `start`, `end`, `value: SpanStyleValue`, `phase` | — | Task 0590; formats the byte range `start..end` of the clip's `content` (char boundaries, non-empty); `{ key, value }` with `color` / `weight` / `italic` / `underline` / `size` (`null` clears that override) or `clear` (no value: every override); history label `setTextFormat`, a gesture for colour/size drags; `invalidEdit` for a bad range or value, a non-text clip or more than 256 spans, `trackLocked` |
| `addTextTemplate` | `template: TextTemplate`, `at: Time` | `ClipId` | Task 0590; `{ content, style, animations: { slot, effect }[], position: Vec2 \| null }`: one undo step (`addText`) adds the title to the top free text track at `at` with its style, the animations (default durations) and the position; `invalidEdit` for an unknown package, a repeated slot, a combo with in/out or an invalid style |
| `listTextPresets` / `saveTextPreset` / `deleteTextPreset` | — / `clip`, `name` / `id` | `TextPreset[]` | Task 0590; `{ id, name, style: TextStyle }` in `presets.json` (`textPresets`), not undoable; saving copies the committed style of a text clip; apply with `setTextStyle` `preset` |
| `listFonts` | — | `FontFamilyInfo[]` | Task 0510; async, waits for the start-up font scan; `{ family, source: bundled \| imported \| system, styles: { weight, italic }[] }`, sorted by name |
| `importFonts` | `paths: string[]` | `FontImport` | Task 0510; copies to `<app data>/fonts/` (dedup by blake3), new library generation; `{ families, rejected: { path, reason: notAFont \| unreadable }[] }`; `io` when the folder cannot be written; not an undoable edit |
| `importFontsDialog` | `filterLabel` | `FontImport \| null` | Task 0510; `.ttf .otf .ttc` file dialog, then `importFonts` |
| `listEffects` | — | `EffectInfo[]` | Task 0530; the installed effect packages, immutable for the session (call once, filter locally), sorted by id; `hidden` packages are left out and a broken one was logged at start-up; `{ id, version, kind, category, name, description?, tags, params: ParamInfo[], preview?, defaultDuration?, looping, slots }`, `ParamInfo.spec` is tagged by `type`; animations (0580) fill `slots` (`in` / `out` / `combo`) and `looping` marks a combo that repeats every duration; `textOnly` (task 0590) marks a reveal package that works on titles only (category `text`) |
| `addEffect` | `clips`, `effect: EffectId`, `settings: EffectSettings \| null`, `index: number \| null` | — | Task 0540; `filter`, `adjust` or `effect` on every listed clip that draws; a filter or `adjust` replaces the clip's instance of the same kind (a `single` package such as `mask` its own instance); a stackable `effect` is inserted at `index` (`null` appends) even when the clip already has one (task 0570); `settings` `{ params, mix, lut }` static starting values; `invalidEdit` for a wrong package, value or LUT |
| `removeEffects` | `refs: EffectInstanceRef[]` | — | Task 0540; `{ clip, effect }` |
| `moveEffect` | `effect: EffectInstanceRef`, `index: number` | — | Task 0570; moves the instance to `index` of its clip's whole `effects` list (its position after the move, clamped); one `moveEffect` entry, nothing recorded when it is already there |
| `setEffectEnabled` | `refs`, `enabled` | — | Task 0540; the eye toggle |
| `setEffectParam` | `refs`, `param`, `value: ParamValue`, `at`, `phase` | — | Task 0540; gesture; `param` `"mix"` is the intensity; keyframed params get the keyframe at `at`; checked against the manifest |
| `resetEffect` | `refs` | — | Task 0540; defaults, intensity 1, no keyframes; keeps the LUT |
| `addAdjustmentClip` | `track: TrackId \| null`, `start`, `duration \| null`, `effect`, `settings \| null` | `ClipId` | Task 0540; `null` track = new adjustment track at the top of the overlays; `overlap` on an occupied span |
| `autoAdjust` | `clips`, `at` | — | Tasks 0540 and 0950, async; renders up to 5 frames spread over each media clip alone at 256 px, sets `temperature`, `tint`, `exposure`, `blacks`, `whites`, `contrast`, `brightness`, `vibrance` of its `adjust` (added if absent; a keyframed one gets a keyframe at `at`); one `autoAdjust` entry; `invalidEdit` without a media clip, `io` without a frame, `unavailable` without a GPU |
| `applyEffectToAll` | `source: EffectInstanceRef`, `at` | — | Task 0540; the static values at `at` of a filter, `adjust` or an effect that reads faces (`EffectInfo.faces`) onto every other clip of the unlocked video tracks |
| `importLut` | `clips`, `path` | `LutId` | Task 0540, async; parses the `.cube` off the main thread (`invalidLut`, `fileNotFound`, `io`), reuses a LUT with the same file, sets it on each clip's `adjust` (added if absent); one `importLut` entry |
| `setEffectLut` | `clips`, `lut: LutId \| null` | — | Task 0540; set or clear the `adjust` LUT |
| `relinkLut` | `id: LutId`, `path` | — | Task 0540, async; "Locate…" for a missing LUT; undoable path change |
| `listPresets` / `savePreset` / `deletePreset` | — / `source`, `at`, `name` / `id` | `UserPreset[]` | Task 0540; `presets.json` in the app config folder, not undoable; a preset holds an `adjust` instance's static non-default params (no keyframes, intensity or LUT) |
| `applyPreset` | `clips`, `id` | — | Task 0540; `addEffect` with the preset (migrated; `invalidEdit` for a newer package version) |
| `removeTrack` | `id` | — | Refuses the main track |
| `renameTrack` | `id`, `name` | — | Non-empty |
| `setTrackVolume` | `track`, `volume: number`, `phase` | — | Task 0610 (F2.81); linear 0..=4; gesture; works on locked tracks; the current value records nothing; `invalidEdit` for an unknown track or a value out of range |
| `setTrackAudio` | `track`, `audio: TrackAudio`, `phase` | — | Task 0730 (F3.16, F3.24); the whole mixer strip; gesture; works on locked tracks; `invalidEdit` for an unknown track or a setting out of range |
| `setMasterVolume` | `volume: number`, `phase` | — | Task 0610 (F2.81); linear 0..=4; gesture; `invalidEdit` out of range |
| `setMasterLimiter` | `enabled: boolean` | — | Task 0611; the −1 dBTP master true-peak limiter on/off; one history entry (`setMasterLimiter`), none when unchanged |
| `renameProject` | `name` | — | Non-empty |
| `setProjectMetadata` | `patch: MetadataPatch` (`title`, `description`, `hashtags`, `chapters`; `null` or left out = keep) | `MetadataView` as it is now | Task 0990 (F4.20); one history entry, none when unchanged; the answer lets *Copy* use a text saved a moment ago; `invalidEdit` over a limit |
| `cancelGesture` | — | — | Escape, blur, lost pointer capture |
| `undo` / `redo` | — | `bool` | `false` = nothing to do (no event) |
| `jumpToHistory` | `index` | `bool` | Any number of steps as one revision |

### 4.2 Project files and lifecycle

| Command | Arguments | Returns | Notes |
|---|---|---|---|
| `newProject` | `settings?: ProjectSettings` | — | Prompts are the UI's job. Without `settings` the first video may set the frame rate |
| `openProject` | `path: string` | — | Parse → migrate → validate → resolve paths → recent |
| `saveProject` | — | `bool` | `false` = never saved; UI runs Save As |
| `saveProjectAs` | `path: string` | — | |
| `setProjectSettings` | `settings` | — | One undo step |
| `listRecovery` | — | `RecoveryEntry[]` | Orphans only |
| `restoreRecovery` | `id: Uuid` | — | Adopts the entry under this session |
| `discardRecovery` | `id: Uuid` | — | |
| `confirmClose` | — | — | Only after Save / Don't save |
| `takeLaunchPath` | — | `string \| null` | Taken once at start-up |
| `getAppInfo` | — | `AppInfo` | `version`, `gpu?`, `previewMode` |
| `getAboutInfo` | — | `AboutInfo` | `version`, `buildProfile` (`debug`/`release`), `commit?`, `ffmpegVersion`, `ffmpegLicense`, `logDir?`; static, for the About dialog |
| `openLogsFolder` | — | — | Opens the log folder in Explorer (created if missing); `unavailable` when logging to a file is off |

### 4.3 Media

| Command | Arguments | Returns | Notes |
|---|---|---|---|
| `importMedia` | `paths: string[]` | `JobId` | Files or folders; ≤ `MAX_IMPORT_FILES` |
| `importMediaDialog` | `filterLabel: string` | `JobId \| null` | Native file dialog; `null` = cancelled |
| `cancelJob` | `id: JobId` | — | Cancels cooperatively |
| `generateProxies` | `media: MediaId[]` | `JobId[]` | Makes smaller copies for the preview ([06](06-media-pipeline.md) §6.2), ahead of automatic ones; stage `makingProxy`. No job for an item whose proxy is ready; the running job for one being made. No undo step, never dirty. `invalidEdit` (empty, unknown, cannot have one), `unavailable` (no preview engine, file offline or changed), `busy` (cache being cleared); job results also `diskFull`, `cacheFull`, `fileNotFound`, `io` |
| `removeProxies` | `media: MediaId[]` | — | Cancels their jobs and deletes the files; not made automatically again this session; items without a proxy are fine |
| `getProxyStates` | — | `ProxyStates { revision, media: { id, state }[] }` | `state`: `notEligible`, `none`, `queued`, `generating`, `ready`, `failed`; every media item of the project; later changes come as `proxy-states-changed` |
| `renderPreviewCache` | — | `JobId` | Renders the heavy parts of the open timeline for the preview ([07](07-preview-and-render.md) §4.4), also when `autoRenderCache` is off; kind `renderCache`, stage `renderingPreview`. Returns the live job if there is one; ends at once when nothing is missing. An edit cancels it. No undo step. `unavailable` (no preview engine), `busy` (cache being cleared); job results also `diskFull`, `cacheFull`, `fileNotFound`, `io` |
| `clearPreviewCache` | — | — | Cancels that job and deletes the rendered parts of the open timeline; nothing is rendered by itself again until the next import, open or `renderPreviewCache` |
| `getRenderCache` | — | `RenderCacheView { projectRevision, ranges: { start, end, state }[] }` | `state`: `needed`, `rendering`, `ready`. Merged, in time order, of the open timeline; light parts and parts with missing media are left out. While `projectRevision` is older than the project's, the ranges may be out of date. Later changes come as `render-cache-changed` |
| `listJobs` | — | `JobList` | The unfinished jobs in start order (§8); later changes come as `jobs-changed` |
| `removeMedia` | `ids: MediaId[]` | — | Batch with the clips that use them |
| `relinkMedia` | `id`, `path`, `allowMismatch` | `JobId` | Rejects a kind change |
| `relinkMediaFolder` | `folder: string` | `JobId` | Matches by fingerprint |
| `revealMedia` | `id: MediaId` | — | Explorer / file manager |
| `listAudioInputs` | — | `AudioInput[]` | `{ id, name, isDefault, channels }`, the default first; `unavailable` when the audio system fails (task 0610 B4) |
| `openRecorder` | `input: string \| null`, `channel: InputChannel` | `RecorderInfo` | `{ input, name, sampleRate, channels }`; opens the input for the Voiceover panel and starts `recorder-status`; again = switch (an active take is discarded); `microphoneBlocked` (OS privacy setting) or `unavailable` |
| `closeRecorder` | — | — | Discards an active take, closes the device, one `closed` status; idempotent |
| `startRecording` | `timelineSound: boolean, playTimeline: boolean` | — | Writes `Voiceover <date time>.wav` next to the project (or `Music/Cutframe`); with `playTimeline` it then plays the timeline from the playhead (paused first, loop off for the take, silent with `timelineSound: false`), without it the transport stays paused and the take goes at the playhead (task 0611 B4); `unavailable` / `busy` / `io` |
| `stopRecording` | — | `JobId` | Pauses, closes the file and starts a job that resamples a take whose clocks drifted ≥ 1 ms (stage `aligningTake`), then (stage `probing`) adds the take on a new track "Voiceover N" (`AddVoiceover`, one undo step `recordVoiceover`) in sync with what was heard (`recordingLatency` added); `unavailable` when not recording |
| `discardRecording` | — | — | Pauses and deletes the take; `unavailable` when not recording |
| `extractAudio` | `media: MediaId[]` | `JobId` | 16-bit stereo WAV per item, next to the project (`<folder>/<name> audio/`) or `Music/Cutframe` when unsaved; added as one undo step (`extractAudio`); stage `extractingAudio`; `media-job-report` per item (`path` = the new file); cancel deletes the files (task 0610 B3) |
| `measureLoudness` | — | `JobId` | The whole timeline through the master stage at the project rate, measured (EBU R128, no encoding); stage `measuringLoudness` (samples done / samples); `loudness-report` then `job-finished`; a second call cancels the running one; an empty timeline reports every value `null` (task 0611 B3) |

### 4.4 Preferences, cache and recent projects

| Command | Arguments | Returns |
|---|---|---|
| `getPreferences` | — | `Preferences` |
| `setPreferences` | `preferences` | `Preferences` (the stored value) |
| `getCacheInfo` | — | `CacheInfo` |
| `clearCache` | — | `CacheInfo` |
| `listRecentProjects` | — | `RecentProject[]` |
| `removeRecentProject` | `path` | — |
| `renameProjectFile` | `path`, `name` | — |
| `duplicateProjectFile` | `path`, `name` | — |
| `trashProjectFile` | `path` | — |
| `revealProjectFile` | `path` | — |

Every recent-project command is **guarded**: it only acts on a path the app recorded and that is not
the open project ([04](04-persistence-and-lifecycle.md) §7), so the webview cannot use these commands
to touch arbitrary files.

### 4.5 Updates (F0.12)

| Command | Arguments | Returns | Notes |
|---|---|---|---|
| `checkForUpdate` | — | `UpdateInfo \| null` | `unavailable` when checks are off (debug build without `CUTFRAME_UPDATER=1`, the `e2e` build, placeholder or invalid updater key) or the server cannot be reached; while a download runs or is ready it returns that update without a request |
| `installUpdate` | — | — | Starts the download of the checked update and returns at once; progress via `update-progress`; a second call is a no-op (after `ready` it re-sends `ready`); `internal` when nothing was found |
| `restartApp` | — | — (only on failure) | With a `ready` update: re-verifies, then on Windows starts the NSIS installer (`passive`, `/R` restarts the app) and exits; on macOS replaces `Cutframe.app` in place (an admin prompt only where its folder is not writable) and restarts; `updateNotWritable` (macOS) when the app runs translocated or its folder cannot be written; otherwise a plain restart. No unsaved-changes check: the UI prompts first, as for `confirmClose` |

Backend: `src-tauri/src/updater.rs` (`UpdateSlot`: idle → available → downloading → ready →
installing; a failed download goes back to available, a failed install back to ready). The plugin's
JS API has no capability; the endpoint and key are `plugins.updater` in `tauri.conf.json`.

### 4.6 Export (tasks 0390, 0400 and 0650, export.md §6, export-extended.md §4)

| Command | Arguments | Returns | Notes |
|---|---|---|---|
| `getExportCapabilities` | — | `ExportCapabilities { probed, encoders: EncoderStatus[] }` | Never blocks. The first call of a session (or the first proxy job) starts the encoder probe (a job with stage `probingEncoders`, about 1-3 s of test encodes) and returns `probed: false` with no encoders; `export-capabilities-changed` brings the result once; later calls return the cache |
| `checkExport` | `settings: ExportSettings` | `ExportCheck` | Async, file-system queries on a blocking worker; never touches the `Document`. For a video it starts the probe if needed; before it finished `encoder` is `null` and `codecUnavailable` is not reported (audio and stills need no probe). `invalidEdit` for a frame rate or custom bitrate outside the allowed values, or a still `time`, a range end or a `frame` cover `time` outside ±2^53 flicks |
| `startExport` | `settings: ExportSettings`, `overwrite: bool` | `JobId` | Async. Re-runs the check on the current snapshot and starts the export job at once. `busy` while a video or audio export runs (never for a still), `fileExists` when the target exists without `overwrite`, `invalidEdit` for bad settings or a blocking issue, `unavailable` without a GPU (video and stills; audio needs none) |
| `suggestCovers` | `range: ExportRange \| null` | `JobId` | Task 0950 (`auto-enhance-cover.md` §3). Stage `choosingCover` (frames looked at / all), then `cover-suggestion-report { jobId, covers: { time, hasFace }[] }` (best first, at most 3, empty without a usable frame) and `job-finished`; pictures at `media://cover-suggestion/<jobId>/<index>` until the next search finishes. Cancels a search still running. `unavailable` without a GPU (as the job's result: media offline in every frame), `invalidEdit` for an empty timeline or range |
| `revealExportedFile` | `path: string` | — | Async. Explorer at the file, selected (the same helper as `revealMedia`). Only for a path a finished export of this session produced (`exportReport`'s `done.path`; compared case-insensitively after `std::path::absolute`, or after `canonicalize`): otherwise `invalidEdit`; `fileNotFound` when it is gone, `unavailable` when the shell fails |
| `openExportedFile` | `path: string` | — | Async. Opens the file with the default app for its type (player, image viewer) through the opener plugin's Rust API (the plugin is not registered for the webview). Same rule and errors as `revealExportedFile` |

`EncoderStatus` is `{ codec: "h264" \| "hevc", encoder, hardware, available }`, one per candidate in
priority order, H.264 first; `encoder` is `nvenc`, `qsv`, `amf`, `mfHardware`, `mfSoftware`,
`openH264`, `videoToolbox` or `videoToolboxSoftware` (the same keys as `CUTFRAME_ENCODERS`; the
list holds only the platform's chain, so Windows never reports the VideoToolbox kinds and macOS
never the Windows ones).

- **`ExportSettings`** is `{ path, target }`, with `target` one of
  `{ kind: "video", settings: VideoExportSettings, range: ExportRange | null, cover: ExportCover |
  null }`, `{ kind: "audio", format: "wav" | "mp3" | "aac", range: ExportRange | null }` (16-bit
  PCM WAV; MP3 320 kbps CBR; AAC-LC 256 kbps in `.m4a`; stereo at the project sample rate, the
  timeline or the range to the sample) or `{ kind: "still", format: "png" | "jpeg",
  time }` (the canvas size; the frame that contains `time`, clamped to the timeline like the
  preview's playhead). `path` is folder + name; the target's extension (`.mp4`; `.wav`, `.mp3`,
  `.m4a`; `.png`, `.jpg`) is appended when the name has none, any other is `invalidPath`.
  `VideoExportSettings` is `{ codec, resolution: "project" | "p480" | ... | "p2160", frameRate?,
  quality: { kind: "low" | "recommended" | "high" } | { kind: "custom", kbps }, encoder? }`
  (`encoder: null` = automatic with fallback, a value = only that encoder).
- **`ExportRange`** (task 0650) is `{ start, end }` in timeline flicks, `start` inclusive, `end`
  exclusive; `null` (or a missing field) is the whole timeline. A video covers the frames that
  contain `start` through `end - 1` on the export frame grid (the file starts at 0, audio starts
  with its first frame); an audio-only export the samples `floor(start x rate)` to
  `samples_before(end)`. An `end` past the timeline is clamped; `start < 0`, `end <= start` or
  `start` at or after the timeline end is the blocking issue `invalidRange`. `ExportCheck`
  (`duration`, `frames`, `estimatedBytes`, `lowDiskSpace`) then describes the range.
- **`ExportCover`** (task 0650, video only) is `{ kind: "frame", time }` (the frame that contains
  `time`, clamped to the timeline, any time) or `{ kind: "image", path }` (absolute, `.jpg`,
  `.jpeg`, `.png`, `.webp`, `.bmp`, case-insensitive; otherwise, or when the file is missing or a
  folder, the blocking issue `coverMissing`; the file is not decoded by the check). The cover is
  embedded in the MP4 and, once the export is done, becomes the project's home-screen cover
  (`RecentProject.cover`, [04](04-persistence-and-lifecycle.md) §7).
- **`ExportCheck`** is `{ width, height, frameRate, duration, frames, videoKbps, audioKbps,
  sampleRate, estimatedBytes, freeBytes?, encoder?, stillTime?, issues, canStart }`; byte counts
  are decimal strings. Per target: audio has `width = height = frames = videoKbps = 0`,
  `duration` to the sample, `audioKbps` 1536 (WAV at 48 kHz), 320 or 256 and an estimate (exact
  for WAV); a still has the canvas `width`/`height`, `frames = 1`, `duration = 0`, `stillTime` =
  start of the frame shown and an upper-bound `estimatedBytes` (raw RGB, for the disk check
  only); `encoder` is `null` for both. `issues` lists every `ExportIssue` at once: blocking
  `emptyTimeline`, `invalidPath`, `folderMissing`, `outputIsSource { media }`, `mediaOffline {
  media }` (one per media; with a range only the clips that overlap it, for a still only the
  clips at its time, plus the clips at a `frame` cover's time), `codecUnavailable` (video only),
  `fileLocked`, `invalidRange`, `coverMissing`, `cutoutNotReady` (one per `clip` that is seen in the
  exported part or its cover frame and lacks a matte anywhere in what it shows), `facesNotReady` (the same for the faces of a retouch effect); non-blocking `fileExists` (start with `overwrite`), `lowDiskSpace` (free
  < 1.2 x estimate) and `frameRateDiffers { footage }` (video only: most of the footage on the whole timeline
  has the rate `footage`, which does not suit the rate of this export, `ExportCheck.frameRate`; task 1003).
- **The export job** reports `job-progress` with the stages `exportPreparing` (probe wait,
  encoder, muxer; `progress: null`), `exportEncoding` (`progress` = frames handed to the encoder /
  frames, audio encoder blocks / blocks, or 0 → 1 for a still; never goes back after an encoder
  fallback) and `exportFinalizing` (`null`). The ETA is view math on that stream (export.md
  §5.1). It ends with `export-report` then `job-finished` (below); `cancelJob` stops it within a
  frame (an audio block) and deletes the partial file (no report, result `cancelled`). One video
  or audio export at a time (`ExportSlot`, dedicated `export` thread); a still is a short job on
  the pool that does not take the slot, so it may run alongside one (route events by `jobId`) and
  the quit guard's `exporting` ignores it. Every export renders the snapshot taken by
  `startExport`, so edits, undo and opening another project do not affect it. A `done` export
  registers its path for `revealExportedFile` / `openExportedFile` before its report.

Backend: `src-tauri/src/export/` (`probe.rs`: `EncoderProbe`, cached in `AppState`; `mod.rs`:
`check`, `prepare`, `start`, the job; `files.rs`: `ExportedFiles`, the session's exported files),
`engine::export` ([06](06-media-pipeline.md) §11).

### 4.6b Captions (task 0710, design `captions.md` §4)

| Command | Returns | Notes |
|---|---|---|
| `listSpeechModels()` | `SpeechModelInfo[]` | `{ model: "accurate" \| "fast", bytes, downloaded, partialBytes? }` (byte counts are decimal strings) |
| `deleteSpeechModel(model)` | `null` | `busy` while a transcription runs |
| `startTranscription(settings)` | `JobId` | `TranscriptionSettings { model, language?, style, positionY, maxChars, allowDownload, keepFillers }`; stages `downloadingModel` / `extractingAudio` / `transcribing`, then `transcription-report` and `job-finished`; immediate `busy`, `invalidEdit` (nothing audible, over 60 min, unknown language, settings out of range), `unavailable` (model missing without `allowDownload`, CPU without AVX2/FMA); job results `cancelled`, `network`, `modelRejected`, `io`, `internal` |
| `splitCaption(clip, at)` | right half `ClipId` | `at` is a **UTF-8 byte** offset of the content (`splitCaption`) |
| `mergeCaptions(clips)` | merged `ClipId` | consecutive captions of one track (`mergeCaptions`) |
| `importSubtitlesDialog(filterLabel, style, positionY)` | `SubtitleImport \| null` | `.srt .ass .ssa .lrc`; one new caption track (`importSubtitles`); `{ track, captions, skipped }`; `invalidSubtitles`, `io`, `invalidEdit` |
| `exportSubtitlesDialog(track, format, filterLabel)` | written path `\| null` | `format: "srt" \| "txt"`; `invalidEdit` for a track that is not a caption track |

Caption tracks (`TrackKind` `"caption"`), word timings (`words` on text sources), `TextStyle.highlight`
and `TextStyleValue` `{ key: "highlight" }` reach the UI through the project state and
`setTextStyle`. Batch styling is one `setTextStyle` with every clip of the track; timing edits are
`trimClip` / `moveClips`; text edits are `setText`. Burn-in is the normal render of visible caption
tracks. Backend: `src-tauri/src/captions.rs` (`TranscriptionSlot`, the job), `src-tauri/src/models.rs`
(`ModelStore` with the resumable download, shared with the cutout models), `app_core::{captions, subtitles}`, `engine::speech`, `crates/speech`.

### 4.6c Face blur (task 0765, design `face-tracking.md` §4, ADR-0013)

| Command | Returns | Notes |
|---|---|---|
| `startFaceBlur(request)` | `JobId` | `FaceBlurRequest { clip, mode: "blur" \| "mosaic", strength }` (`strength` 0.005..=0.15); stage `detectingFaces` (analysed grid frames / total, cached ones done at once), then `face-blur-report` and `job-finished`. The result is one `privacy-blur` instance per face (centre, width, height keyframed; `mix` hold keys where the face is gone), applied as one undo step `blurFaces` once no gesture is open. Immediate `busy`, `invalidEdit` (unknown clip, not a video/image/freeze clip, strength out of range), `trackLocked`, `unavailable` (media offline, `privacy-blur` missing or without its params, source range over 60 min); job results `cancelled` (also when the project was replaced), `unavailable` / `io` (decode), `invalidEdit` (clip deleted meanwhile), `trackLocked`, `internal` (model) |
| `startFindFaces(clip)` | `JobId` | task 0775. The same analysis, cache, slot, stage, checks and errors, but blurs nothing: it stores the faces as `TrackedRegion`s of kind `face` in one undo step `findFaces` (none when every face is known), then sends `faces-found-report { jobId, clip, faces, added, skipped, meetings }`: all the clip's faces the run saw, how many are new, how many did not fit, and how often two faces met so that their tracks were cut |

Cancel is `cancelJob`; quit cancels it. No frames, detections or keyframes cross IPC: the new
instances arrive in the next `ProjectState`. Backend: `src-tauri/src/face_blur.rs` (`FaceBlurSlot`,
the `faces-v1.json` cache, the job, the `Detect` seam), `engine::media::analysis`, `crates/vision`,
`app_core::tracking` and `AddFaceBlurs`.

### 4.6d Object tracking (task 0766, design `region-tracking.md` §4, ADR-0013 amendment 2026-12-16)

| Command | Returns | Notes |
|---|---|---|
| `startObjectTracking(request)` | `JobId` | `ObjectTrackingRequest { clip, at, center, size }` (box in the clip's upright source, 0..1, at least 2 % per side, inside the picture; `at` = the playhead, inside the clip). Stage `trackingObject` (frames followed / frames of the used range, both directions), then `object-tracking-report` and `job-finished`. Stores one `TrackedRegion` as one undo step `trackObject` once no gesture is open. Immediate `busy`, `invalidEdit` (unknown clip, not a video media clip, `at` outside, bad box), `trackLocked`, `unavailable` (offline, range over 60 min); job results `cancelled` (also when the project was replaced), `unavailable` / `io` (decode), `invalidEdit` (clip deleted or its media changed meanwhile) |
| `renameTrackedRegion(region, name)` | — | `renameTrackedObject`; blank = default name ("Object {number}", shown by the UI). `invalidEdit` |
| `removeTrackedRegion(region)` | — | `removeTrackedObject`; keyframes made from it stay. `invalidEdit` |
| `blurTrackedRegions(request)` | `EffectInstanceId[]` | `RegionBlurRequest { clip, regions, mode, strength }`: one `privacy-blur` per region (1 to 8 different ones), all one undo step `blurTrackedObject`; a region already blurred in the clip gets its blur rewritten. `EffectInstanceView.region` tells whose blur it is. `invalidEdit`, `trackLocked`, `unavailable` (`privacy-blur` missing) |
| `followTrackedRegion(request)` | — | `FollowRegionRequest { follower, source, region, at }`: keys the follower's position (`followObject`), keeping its offset from the object at `at`. `invalidEdit`, `trackLocked` |
| `attachTrackedRegion(request)` | — | `AttachRegionRequest { instance, region }`: keys the effect's point (and size for `privacy-blur` / `mask`) to a region of the same clip (`followObject`). `invalidEdit`, `trackLocked` |

`ProjectView.trackedRegions` lists `TrackedRegionView { id, media, kind, number, name?, start, end }`
(media-time span); `ClipView.trackedRegions` the ids of the regions inside the clip's used range. No
samples cross IPC: the engine draws the tracked box (`setPreviewOverlay.region`, §4.7). Backend:
`src-tauri/src/object_tracking.rs` (`TrackingSlot`, the grid, the job), `vision::region`,
`engine::media::analysis::analysis_frames_backward`, `app_core::{tracking, placement}`.

### 4.6d-2 Motion analysis (task 0770, design `motion-analysis.md` §8)

| Command | Returns | Notes |
|---|---|---|
| `startSceneDetection(clip)` | `JobId` | Stage `detectingScenes`, then `scene-detection-report { jobId, clip, cuts }` and `job-finished`. Splits the clip at its cuts as one undo step `splitAtSceneCuts`; `cuts` 0 changes nothing |
| `startStabilization(clip, level)` | `JobId` | `level` `light` \| `medium` \| `strong`. Stage `analyzingMotion` over the used range and 1 s on both sides, then `stabilization-report { jobId, clip, zoom }` and `job-finished`. Stores the motion and stabilises the clip as one undo step `stabilizeClip` |
| `setStabilization(clip, level)` | — | No job: another level of a clip whose motion is stored (`stabilizeClip`, else `unavailable`), `null` turns it off (`removeStabilization`) |
| `startAutoReframe(request)` | `JobId` | `AutoReframeRequest { clips, region }` (`region`: a tracked object to follow, one clip only; `null`: the main face of each scene). Stage `findingSubject`, then `auto-reframe-report { jobId, reframed, withoutSubject, unchanged }` and `job-finished`. One undo step `autoReframe` |

Immediate errors: `busy` (a job of the same kind runs), `invalidEdit` (not a video media clip, a loop, a foreign region),
`trackLocked`, `unavailable` (offline, over 60 minutes, over 54 000 frames for the stabilisation). Job results:
`cancelled` (also when the project was replaced), `stale` (the clip was trimmed, retimed or deleted meanwhile; a
stabilisation is only stale when it was deleted), `unavailable` / `io` (decode), `trackLocked`, `internal` (face model).
`ClipView.motionCovered`: the motion of all the clip shows is stored. No samples cross IPC. Backend:
`src-tauri/src/motion_analysis.rs` (`MotionSlots`, the three jobs), `engine::media::analysis::source_frames`,
`vision::{SceneDetector, MotionEstimator}`, `app_core::{motion, tracking::reframe}`.

### 4.6d-3 Object removal (task 0940, design `object-removal.md` §7)

| Command | Returns | Notes |
|---|---|---|
| `startObjectRemoval(request)` | `JobId` | `ObjectRemovalRequest { clip, region, margin }`: a tracked object of the clip, and how much larger than its box the replaced area is on every side (0..1 of the box). Stage `removingObject`, then `object-removal-report { jobId, clip, removal, madeUp }` (`madeUp`: the part of the new picture that no frame shows) and `job-finished`. One undo step `removeObject` |
| `showObjectRemoval(clip, removal, shown)` | — | No job: the clip without the object of a stored removal (`removeObject`), or with it again (`restoreObject`). `invalidEdit`, `trackLocked` |

Immediate errors: `busy`, `invalidEdit` (not a video media clip, an object not inside the clip, a margin outside
0..1), `trackLocked`, `unavailable` (offline, more than 10 minutes of video, transparency). Job results: `cancelled`,
`stale` (the clip was deleted or shows another file), `unavailable` / `io`, `trackLocked`, `invalidEdit`, `internal`.
`ClipView.removals` lists `ClipRemovalView { id, region, number, name?, shown, complete }`, the newest of each tracked
object. `MediaView.patch` marks the generated pixels: the media panel hides them, the relink dialog does not. No
pixels cross IPC. Backend: `src-tauri/src/object_removal.rs`, `engine::media::patch`, `vision::inpaint`.

### 4.6d-4 Search by content (task 0960, design `content-search.md`)

| Command | Returns | Notes |
|---|---|---|
| `getContentSearchStatus()` | `ContentSearchStatus` | `modelBytes`, `modelBytesOnDisk` (decimal strings), `downloaded`; how many videos and images are `searchable`, `pending` and `skipped` (missing, changed or unreadable); the running `job` |
| `startContentIndexing(allowDownload)` | `JobId` | Looks through every video and image not looked through yet, also those added meanwhile. Stages `downloadingModel` (only while the models are missing) and `indexingContent`; `content-index-changed { jobId, media }` after each, then `job-finished`. After a cancel the next run goes on there |
| `searchContent(query)` | `ContentMatch[]` | `ContentQuery`: `{ kind: "text", text }` or `{ kind: "picture", media, time }`. `ContentMatch { media, start, end, best }` in media time, best first, at most 60. Offline; about 0.2 s, the first one about 2 s |
| `deleteContentModels()` | — | The indexes stay |

Errors: `busy` (the job runs), `unavailable` (models not downloaded), `invalidEdit` (the picture to compare with was not
looked through). Job results: `cancelled`, `network` (starting again resumes the download), `modelRejected`, `io`,
`internal`. Nothing here changes the project. No vectors cross IPC. Backend: `src-tauri/src/content_search.rs`,
`src-tauri/src/model_files.rs` (downloads, shared with the captions), `vision::semantic`.

### 4.6d-5 Cutouts (task 0930, design `local-cutout.md` §7, ADR-0018)

| Command | Returns | Notes |
|---|---|---|
| `listCutoutModels()` | `CutoutModelInfo[]` | `{ model: "people" \| "object", bytes, downloaded, partialBytes }`; bytes are decimal strings. `unavailable` without a preview engine |
| `setCutoutSubject(clip, subject, removeBackground)` | — | What the clip's matte shows: `{ kind: "people" }` or `{ kind: "object", region, marks? }`. With `removeBackground` also adds the `cutout` effect, first, unless the clip has one. One undo step `setCutout`. `invalidEdit` (also when nothing would change), `trackLocked`, `unavailable` (package missing) |
| `addCutoutMarks(clip, at, points, keep)` | — | One brush stroke, 1 to 8 points in source UV as shown at timeline time `at`; undo step `cutoutMarks`. `invalidEdit` (people subject, `at` outside the clip or the track, a point too far from the object, over 32 marks), `trackLocked` |
| `clearCutoutMarks(clip)` | — | `cutoutMarks`; `invalidEdit` without marks |
| `getCutoutStates()` | `CutoutStates` | `{ revision, clips: { clip, state }[] }` for every clip with an enabled effect that reads the matte (`EffectInfo.matte`), inside compounds too; later changes come as `cutout-states-changed`. `state`: `ready { gaps }`, `missing { outdated }`, `preparing`, `unavailable` (media offline or changed) |
| `startCutout(clips, allowDownload)` | `JobId` | Makes what is missing for `clips` (empty: for the whole project, without offline clips). Job kind `cutout`, stages `downloadingModel` (KiB) and `cuttingOut` (frames). Not an undo step |

`startCutout` fails at once with `busy`, `invalidEdit` (an unknown clip, or nothing needs a cutout) or
`unavailable` (media offline, model missing without `allowDownload`, more than 60 minutes missing, no preview
engine). Job results: `cancelled`, `network`, `modelRejected`, `diskFull`, `cacheFull`, `io`, `unavailable` (the
file changed or went offline meanwhile), `internal`. What is finished stays, and the next start goes on from there.
Nothing starts by itself: after an edit that makes a cutout `missing` the UI calls `startCutout` again. Backend:
`src-tauri/src/cutout.rs` ([06](06-media-pipeline.md) §6.4).

### 4.6d-5a Faces for retouching (task 1040, design `face-retouch.md` §7, ADR-0020)

| Command | Returns | Notes |
|---|---|---|
| `startFaceAnalysis(clips)` | `JobId` | Finds the faces that are missing for the retouch effects of `clips` (empty: of the whole project, without offline clips). Job kind `faceAnalysis`, stage `detectingFaces` (frames). Not an undo step; no download |

It fails and ends like `startCutout`, and both may run or wait at the same time. `CutoutStates.faces` has the state of every
clip with an enabled effect that reads the faces (`EffectInfo.faces`), in the form of `clips`.

### 4.6d-6 Upscaling (task 0980, design `video-upscaling.md` §7, ADR-0019)

| Command | Returns | Notes |
|---|---|---|
| `startUpscale(clip)` | `JobId` | Makes what the clip shows twice as large, with 1 s to spare on both sides. Job kind `upscale`, stage `upscaling`, then `job-finished`; no other event. It waits while something plays, is edited or exported. One undo step `upscale` |
| `showUpscale(clip, upscale, shown)` | — | No job: the larger picture (`upscale`) or the original again (`showOriginal`). `invalidEdit`, `trackLocked` |
| `removeUpscales(media)` | — | Takes all larger pictures of the video out of the project (`removeUpscale`); the files stay. `invalidEdit` (there is none), `trackLocked` |

Immediate errors of `startUpscale`: `busy`, `invalidEdit` (not a video media clip), `trackLocked`, `unavailable` (offline, not eligible, more than
5 minutes of video), `diskFull`. Job results: `cancelled`, `stale`, `unavailable` (no hardware GPU, no encoder, decode), `io`, `diskFull`,
`trackLocked`, `invalidEdit`, `internal`. `MediaView.upscale` is `{ width, height, bytesPerMinute }`, the upright new size, or `null` for media that
cannot be made larger. `ClipView.upscale` is `{ id, shown, complete }`: the one shown, else the newest that touches what the clip uses.
Backend: `src-tauri/src/upscale.rs`, `engine::media::upscaled`, `engine::upscale`.

### 4.6e Speech tools (task 0720, design `speech-tools.md` §5)

| Command | Returns | Notes |
|---|---|---|
| `getSpeechTracks()` | `SpeechTrack[]` | `{ track, forcesMain, isDefault }`: tracks with something to hear; `forcesMain` when the picture is always cut too (the main track, or one linked to it) |
| `startSilenceAnalysis(track)` | `JobId` | Mixes only the speech of the track into a 10 ms loudness envelope kept in Rust; stage `analysingSpeech`, then `silence-analysis-report` and `job-finished`; immediate `busy`, `invalidEdit` (nothing to hear, over 60 min) |
| `detectSilences(settings)` | `TimeRange[]` | `SilenceSettings { thresholdDb, minSilence, padding }`; instant, for every slider step; `stale`, `invalidEdit` |
| `removeSilences(ranges, cutMain)` | — | The reviewed ranges, one entry (`removeSilences`); `stale`, `trackLocked`, `invalidEdit` |
| `cutWords(words, speechTrack, cutMain, fillers)` | — | `WordRef { clip, index }[]` of one caption track, one entry (`cutWords`, or `removeFillerWords` with `fillers`); `trackLocked`, `invalidEdit` |
| `findFillerWords(track, language)` | `FillerMatch[]` | `language: "pl" \| "en"`; `{ words, text, start, end, tier: "sound" \| "phrase" }`, in time order; changes nothing |
| `listVoices()` | `VoiceInfo[]` | `{ id, name, language }`: the voices of the operating system; empty when there are none |
| `startTextToSpeech(clips, voice, rate)` | `JobId` | Reads titles and captions into WAV files next to the project and adds them (`textToSpeech`); rate 0.5..=2; stage `synthesisingSpeech`, then `text-to-speech-report` and `job-finished`; immediate `invalidEdit` (nothing to read, over 2 000 clips), `unavailable` (no such voice) |

An analysis is `stale` when the clips or the audibility of the tracks it would cut differ from what it
heard, not when the revision grew: unrelated edits keep it and undo makes it valid again.
`TranscriptionSettings.keepFillers` (4.6b) prompts whisper with filler words, for an explicit Polish or
English only; it helps their spelling and does not promise that every one is kept. Backend:
`src-tauri/src/{silence,tts}.rs` (`tts/windows.rs` WinRT, `tts/macos.rs` `/usr/bin/say`),
`app_core::{silence, transcript, fillers}`, `engine::speech::speech_envelope`.

### 4.6f Sound jobs (task 0730, design `pro-audio.md` §5)

| Command | Returns | Notes |
|---|---|---|
| `normalizeLoudness(target)` | `JobId` | Finds the master volume that brings the main timeline to `target` LUFS (−40..=−5), limiter included; stage `measuringLoudness` |
| `normalizeClips(clips, target)` | `JobId` | Measures each clip alone and scales its volume; stage `measuringLoudness` |
| `reduceNoise(clips)` | `JobId` | Learns each clip's background noise and turns noise reduction on (at 50 % where it was off); stage `analysingNoise` |

One of them at a time (`busy`); `invalidEdit` for a target out of range or no clip with sound on an
unlocked track. Each is one undo step, made once no gesture is open; clips deleted or locked while
it measured are left out. `sound-job-report`, then `job-finished`.

### 4.6g Beats (task 0740, design `beats.md` §6)

| Command | Returns | Notes |
|---|---|---|
| `startBeatDetection(clip)` | `JobId` | Finds the beats of the clip's sound and writes them as beat markers, in place of the old ones (`detectBeats`); stage `detectingBeats`, then `beat-detection-report` and `job-finished`; immediate `busy`, `trackLocked`, `invalidEdit` (no sound, over 60 min); job result `stale` when the clip was trimmed, retimed or deleted meanwhile |
| `clearBeats(clip)` | — | Removes the beat markers, also tapped ones; `trackLocked`, `invalidEdit` (none) |
| `cutToBeats(choice, mode)` | `BeatCutReport` | `BeatChoice { track, every, offset }`, `mode: "shorten" \| "split"`; one entry (`cutToBeat`); `{ cuts, tooShort }`; `trackLocked`, `invalidEdit` (nothing to cut, *shorten* with music that belongs to the main track) |

Backend: `src-tauri/src/beats.rs`, `engine::beats` (onsets), `app_core::beats` (tracker, choice).

### 4.6g-2 Sync by audio (task 0810, design `audio-sync.md` §5)

| Command | Returns | Notes |
|---|---|---|
| `startAudioSync(clips)` | `JobId` | Moves the clips that can move to where their sound matches one that stays (main track, locked tracks, else the longest), one entry (`syncByAudio`); stage `comparingSounds`, then `audio-sync-report` and `job-finished`; immediate `busy`, `invalidEdit` (nothing to sync, a clip over 3 h); job result `stale` when a clip was trimmed, retimed or deleted meanwhile |

Backend: `src-tauri/src/audio_sync.rs`, `engine::audio_sync` (offsets), `app_core::command::sync_plan`, `SyncClips`.

### 4.6g-3 Highlights and auto edit (task 0970, design `auto-highlights-edit.md` §7)

| Command | Returns | Notes |
|---|---|---|
| `startHighlightAnalysis(clip)` | `JobId` | Listens to the clip and looks through its video; the analysis is kept in Rust. Stage `ratingMoments`, then `job-finished`, no report |
| `findHighlights(settings)` | `HighlightList` | `HighlightSettings { maxLength, count }` (10 to 180 s, 1 to 10). Instant; best first, fewer or none when there are no more good ones; `stale`, `invalidEdit` |
| `startAddingHighlights(request)` | `JobId` | `AddHighlightsRequest { clip, ranges, name, vertical }`. Copies at the end of the main track, `name 1`, `name 2` in time order, one entry (`addHighlights`); `vertical` also makes the project 1080 x 1920 and reframes the copies (stage `findingSubject`; without it the job is not listed). Then `highlights-added-report` and `job-finished`. `stale`, `trackLocked` and `invalidEdit` come at once when they are known at the start, else as the job's result |
| `startAutoEditAnalysis(media, music)` | `JobId` | 1 to 200 videos and photos and one audio media. Stage `ratingMoments`, then `job-finished`, no report |
| `planAutoEdit(settings)` | `AutoEditPlan` | `AutoEditSettings { pace, length, keepSound, excluded }`. Instant; the same settings give the same plan; `stale`, `invalidEdit` |
| `createAutoEdit(settings)` | — | Plans again under the document lock and adds the edit, one entry (`autoEdit`), which can set the frame rate like `addClips`; `stale`, `trackLocked`, `invalidEdit` (nothing to add) |

Immediate errors of the analyses: `busy` (looking for and adding highlights share one slot), `invalidEdit`, `unavailable` (the
clip or the music is offline, over 60 minutes). Unreadable media of an auto edit is `unused` in the plan, not an error.
An analysis is `stale` once the clip's source or duration, or the content of a file changed or was removed; moving, styling
and captioning keep it, undo makes it valid again, another project drops it. Backend:
`src-tauri/src/{highlights,auto_edit,moments}.rs`, `app_core::{highlights, auto_edit, moments}`.

### 4.6h Versions and archive (task 0800, design `versions-archive.md` §5)

| Command | Returns | Notes |
|---|---|---|
| `listProjectVersions()` | `ProjectVersion[]` | Kept versions of the open project, newest first; unreadable files are left out |
| `createProjectVersion(name)` | `ProjectVersion` | Keeps the committed project under a name of 1 to 100 characters |
| `restoreProjectVersion(id)` | — | Keeps the present state first, then one undo step (`restoreVersion`) |
| `deleteProjectVersion(id)` | — | Deletes it for good |
| `startArchive(folder)` | `JobId` | Copies the project and its files into a new folder there; job kind `archive`, stage `copyingFiles`, then `archive-report` and `job-finished`; immediate `busy`; job result `diskFull` |

Backend: `src-tauri/src/versions.rs`, `src-tauri/src/archive.rs`.

### 4.7 Preview placement

| Command | Arguments | Returns | Notes |
|---|---|---|---|
| `setPreviewRect` | `rect: PreviewRect` | — | Physical pixels, webview-relative |
| `setPreviewVisible` | `visible: bool` | — | Native window show/hide |
| `setPreviewCursor` | `cursor: PreviewCursor` (`default` / `move` / `crosshair` / `grab` / `grabbing` / `ewResize` / `nsResize` / `nwseResize` / `neswResize` / `rotate` / `notAllowed`) | — | ADR-0005 amendment 2026-12-15, Windows only (a no-op elsewhere): the cursor over the native preview window, a Windows system cursor (`rotate` shows the crosshair, `grabbing` the four-way arrow). Stored and shown on `WM_SETCURSOR`; applied at once when the mouse is over the window or captured by it. The input adapter mirrors the CSS cursor to it |
| `setPreviewQuality` | `quality: PreviewQuality` (`full` / `half` / `quarter`) | — | Render size divided by 1, 2, 4 (render-graph §8); a UI preference, next frame, also while playing |
| `setPreviewCompare` | `enabled: bool` | — | Task 0540; the before/after split (left without filters, `adjust`, effects and adjustment clips, right with them, a white divider); preview and `renderFrame` only, never saved or exported; reset to off on project close |
| `setPreviewView` | `view: PreviewView { zoom: { kind: "fit" } \| { kind: "percent", percent }, panX, panY }` | — | `percent` clamped to `PREVIEW_ZOOM_MIN_PERCENT..=PREVIEW_ZOOM_MAX_PERCENT` (25–400), pan in canvas fractions from the centre clamped to ±0.5 (`null` = 0), ignored at `fit`; black outside the canvas |
| `setPreviewOverlay` | `overlay: PreviewOverlay { selected: ClipId[], guides: ({ axis: "vertical", x } \| { axis: "horizontal", y })[], pixelRatio }` | — | Task 0360. What the engine draws over the paused picture: outlines on the selected clips' layers, handles on the handle clip, guides in canvas pixels. `pixelRatio` (`devicePixelRatio`) clamped to 0.5–8, `null` = 1; a `null` guide coordinate drops the guide; at most 32 guides. Optional `mask` (task 0560) and `cutout: { clip, draft: Vec2[], keep }` (task 0930: the stored brush marks where the object is and the stroke being drawn in source UV, green keeps and red removes; without `region` it also gives `PreviewLayout.region`), `region: { clip, draft?: RegionBox, tracked?: TrackedRegionId }` (task 0766: the box being drawn in source UV, white; a stored region's box at the frame, yellow); `PreviewLayout.region { clip, origin, uAxis, vAxis }` maps source UV to window pixels for the drag. Optional `faces: { clip, faces: { region, chosen }[] }` (task 0775): numbered boxes of the faces to choose from; `PreviewLayout.faces { region, corners }[]` are those at the frame, for clicks. Send on selection change, guide change (≤ once per animation frame), DPR change and start-up |
| `getPreviewLayout` | — | `PreviewLayout` | Task 0360. The last `preview-layout` (start-up, webview reload); empty without an engine or before the first paused frame |

`setPreviewRect` and `setPreviewVisible` are called by a `ResizeObserver` in `PreviewArea`, not by a
user action. The first six are infallible and fire-and-forget (nothing happens without a preview
engine).

**Preview layout** (`preview-manipulation.md` §4). Every coordinate of `PreviewLayout` is in
preview-window pixels: physical pixels, origin at the top left of the `setPreviewRect` rectangle,
`y` down (from a pointer event: `(clientX - area.left) x devicePixelRatio`). `canvasRect` is where
the canvas is drawn (one canvas width is `canvasRect.width` window pixels: the unit of
`position.x`); `layers` (bottom to top) carry `clip`, `corners` (the visible cropped quad: images of
the source's top left, top right, bottom right, bottom left), `pivot` (the clip centre after
position, kept fixed by scale and rotation) and `locked`; `handles` is `{ clip, rotate }` for exactly
one selected clip with a layer on an unlocked track (its corner handles are its layer's corners), else
`null`. A source preview has no layers. The UI hit-tests and computes drag values from it; it never
rebuilds a transform.
Full screen needs no command: the main window goes full screen and the child window follows the
rectangle (ADR-0005 amendment §5).

### 4.8 Playback and transport

The engine owns the playhead (task 0330, playback.md §8). Every handler is synchronous and never
blocks (measured: about 0.2 µs on average); all fail with `unavailable` when there is no preview
engine.

| Command | Arguments | Returns | Notes |
|---|---|---|---|
| `seek` | `time: Time`, `mode: SeekMode` (`exact` / `scrub`) | `u32` seek generation | Clamps to `0..=duration`; `scrub` pauses and plays an 80 ms audio grain, `exact` while playing prerolls again; `invalidEdit` outside ±2^53 flicks |
| `togglePlayback` | — | — | Play at 1x from the playhead, or pause; at the end, play starts at 0 |
| `pausePlayback` | — | — | Pauses on the start of the frame on screen |
| `shuttle` | `key: ShuttleKey` (`reverse` / `pause` / `forward`) | — | J/K/L: rates ±1, 2, 4, 8; only 1x has sound |
| `stepFrames` | `frames: i32` | `u32` seek generation | Pauses, then moves whole frames, clamped |
| `setLoop` | `on: bool` | — | Loops the whole timeline (the media item while a media target plays) |
| `getPlayback` | — | `PlaybackTick` | The current state (start-up, webview reload); paused at 0 without an engine |
| `setSkim` | `time: Time \| null` | — | Task 0340. While paused the preview shows `time` (clamped) instead of the playhead, no sound, no generation, no tick; `null` shows the playhead. Ignored while playing; play, a target change and a new project clear it. `invalidEdit` outside ±2^53 flicks; a no-op without an engine |
| `setPlaybackTarget` | `target: PlaybackTarget` (`{ kind: "timeline" }` / `{ kind: "media", media }`) | `u32` seek generation | Task 0340. Pauses, clears the skim, a new generation; `media` plays that item alone at media time 0 (the transport commands then act on media time), `timeline` returns to the kept timeline playhead. Same target: no change. `invalidEdit` for media not in the project. A new project plays the timeline |

The UI mirrors the transport from `playback-tick` and ignores a tick whose `seek` is older than the
last generation `seek`, `stepFrames` or `setPlaybackTarget` returned; `playheadStore.seekTo` sends
`scrub` at most once per animation frame while the ruler is dragged and `exact` on press, release
and jumps. The tick's `time` is media time while `target` is a media item, and never the skim time.

### 4.9 AI connector (MCP, tasks 0900/0910/0920)

The local MCP bridge is described in [01](01-system-context.md) §1.1 and `docs/design/mcp-server.md`.
The UI only reads its state and asks for client snippets; the AI client's own calls do not go
through these commands. Its edits do arrive as `project-changed`, and one that opens or changes a
project while the home screen shows brings the editor up.

| Command | Arguments | Returns | Notes |
|---|---|---|---|
| `getMcpStatus` | — | `McpStatus` | `{ enabled, listening, endpoint?, error? }`; `mcpStore.ts` reads it at startup, for the AI menu and the Preferences tab |
| `setMcpEnabled` | `enabled: bool` | `McpStatus` | Writes `mcp.json`, starts or stops the bridge, emits `mcp-status-changed`; `io` when the file cannot be written, `unavailable` when the bridge cannot listen (the returned status carries the reason) |
| `getMcpClientConfigs` | — | `McpClientConfigs` | Ready-to-paste snippets for Claude Desktop, Claude Code, Codex and Antigravity, all launching `"<this exe>" --mcp` |
| `getAiClients` | — | `AiClientState[]` | ChatGPT/Codex, Cursor, Antigravity, Gemini CLI and Grok Build: `{ client, detected, connected, configPath }`; `connected` = its configuration starts this executable |
| `connectAiClient` | `client: AiClient` | `AiClientState` | Adds `cutframe` to the client's own per-user MCP settings and keeps the rest of the file (`mcp-server.md` §11). `invalidClientConfig` when the file cannot be parsed (left alone), `io` when it cannot be read or written |
| `installClaudeExtension` | — | `ClaudeExtension` | Downloads this version's `.mcpb` from the GitHub release into Downloads (checked against the published SHA-256) and opens it in Claude Desktop, which asks before installing: `{ path, opened }`; `opened: false` when Claude Desktop is not found (the file manager shows the file). `network` when the download fails or its checksum is wrong, `io` when it cannot be written |

## 5. Errors

Every fallible command rejects with `IpcError`, serialized as `{ kind, message }`:

| `kind` | Raised when | UI reaction |
|---|---|---|
| `invalidEdit` | Any rejected model command (unknown id, wrong kind, empty name, time out of range, a failed gesture commit) | Banner / tooltip; project unchanged |
| `overlap` | A move, drop or ripple would collide | During a drag: keep the last valid state, no banner |
| `trackLocked` | The edit touches a locked track or a locked linked member | Banner naming the gesture |
| `fileNotFound` | Open: the file is gone; also a recent-project action on a missing file | Offer to remove the recent entry |
| `malformedProject` | Not UTF-8 / not JSON / no `schemaVersion` / wrong shape | "Not a project file" |
| `projectTooNew` | `schemaVersion > CURRENT_SCHEMA_VERSION` | "Update the app" |
| `invalidProject` | The file parses but breaks an invariant; a failed migration | "Damaged project"; never repaired |
| `io` | Permission denied, disk full, file locked, a failed write | Retry / report path |
| `unavailable` | No GPU, file manager cannot start | Feature-specific message |
| `internal` | A bug in the backend | "Report this"; log has the message |
| `cancelled` | Only as a `job-finished` result | Remove the job's UI |
| `updateRejected` | The downloaded update or its signature did not verify (or it is not an installer) | "Could not be verified"; nothing installed |
| `updateNotWritable` | macOS: the app cannot replace itself where it is (started from the `.dmg` or Downloads, i.e. translocated, or no write access and the password prompt declined) | "Move it to Applications"; nothing installed, the update stays ready |
| `fileExists` | Export: the target exists and `overwrite` was not set | Ask "Replace?", then call again with `overwrite` |
| `busy` | Export, transcription, silence analysis, beat detection, sync by audio, face blur, object tracking, scene detection, stabilisation, reframe, highlights or auto edit: one is already running | The start button stays disabled while one runs |
| `stale` | `detectSilences` / `removeSilences`: no analysis matches the open timeline (task 0720); result of a beat detection or a sync by audio whose clip changed (tasks 0740, 0810) | "Analyse again" |
| `network` | A speech-model download failed | "Check the connection"; starting again resumes the download |
| `modelRejected` | A downloaded model (speech, cutouts) failed its size or SHA-256 check (deleted) | "Download failed verification"; start again to re-download |
| `invalidSubtitles` | A subtitle file had nothing usable | "Not a subtitle file / no captions" |
| `invalidLut` | `importLut` / `relinkLut`: the `.cube` file is not a usable 3D LUT (the message names the line) | "Not a usable LUT" |
| `microphoneBlocked` | `openRecorder`: the operating system denied microphone access (Windows privacy setting) | Say where to turn it on |
| `diskFull` | Proxies and rendered previews (task 0700): too little free disk space, or a write ran out of it; the partial file was deleted | "Not enough free disk space" |
| `cacheFull` | As `diskFull`: `videoCacheLimitGb` is reached and everything in the store is in use | "Raise the limit in Preferences" |

`message` is English diagnostics for the log. It is **never** shown to the user: the UI translates
`kind` (ADR-0003 §4-5). `ipc/error.rs` has a test that asserts the exact `kind` strings, so renaming
one fails the build rather than silently breaking translations.

**Logged at the boundary.** Every fallible command carries
`#[tracing::instrument(skip_all, err(Debug, level = "warn"))]`, so each failure lands in the log file
as `<command>: … error=<Kind>("<message>")` (the message carries the cause). The gesture commands
`moveClips` and `trimClip` log at `debug`, because a drag over an occupied spot is rejected many
times a second. A test in `commands.rs` fails when a new fallible command lacks the attribute. Failed
jobs are logged in `JobHandle::finish` (`warn`; `cancelled` at `info`). Log files: [01](01-system-context.md).

## 6. Events

| Event | Payload | When |
|---|---|---|
| `project-changed` | `ProjectState` | After any visible change; order by `revision` |
| `frame-rate-notice` | `FrameRateNotice { project, projectRate, matched, footageRate? }` | Right after the `project-changed` of an edit (also an AI client's): `matched` = the project took the rate of its first footage; `footageRate` = new footage that does not suit `projectRate`, once per rate and open project. Both can be set. *Use 25 fps* is `setProjectSettings` with that rate (task 1003) |
| `job-progress` | `{ jobId, stage, progress? }` | ≤ 10 Hz per job, only when it moved, never after `job-finished` |
| `job-finished` | `{ jobId, result: { Ok: null } \| { Err: IpcError } }` | Once per job; a cancelled job reports `Err` with kind `cancelled` |
| `jobs-changed` | `JobList { revision, jobs: { id, kind, stage, state, progress?, subject? }[] }` | A listed job was added, removed or changed state or stage; at most 10 Hz, always the whole list. Not for progress alone. Drop a list with an older `revision` |
| `media-job-report` | `{ jobId, files: MediaFileResult[] }` | Just before `job-finished` for an import or relink; **not** for a cancelled job |
| `open-file-requested` | `{ path }` | A second launch passed a `.cutframe` path, or macOS opened one in the running app (`RunEvent::Opened`) after the UI took the launch path |
| `quit-requested` | `{ unsaved, exporting }` | Close was stopped because the project is dirty or an export runs |
| `proxy-states-changed` | `ProxyStates` | A media item's proxy state or the project's media changed; always all items. Drop one with an older `revision` |
| `cutout-states-changed` | `CutoutStates` | The cutout state of a clip changed, or which clips need one; always all of them. During a job at most once a second. Drop one with an older `revision` |
| `proxy-layers-changed` | `u32` | The number of visible preview layers drawn from proxies changed (0 until the first event): the "Proxy" badge shows while it is not 0 |
| `render-cache-changed` | `RenderCacheView` | The timeline was analysed again (about 1 s after the last edit), a part began or finished rendering, or media went missing or came back; always the whole view. No event for an edit itself: compare `projectRevision` |
| `app-info-changed` | `AppInfo` | The GPU was lost/restarted or the preview gave up |
| `export-capabilities-changed` | `ExportCapabilities` | Once per session, when the encoder probe started by the first `getExportCapabilities` or proxy job finished (before its `job-finished`) |
| `export-report` | `{ jobId, outcome }` | Once per export, just before its `job-finished`; not for a cancelled export. `outcome` is `{ kind: "done", path, bytes, encoder?, elapsedMs, loudness? }` (`encoder` is `null` for audio and stills; `loudness` a `LoudnessMeasurement` of the sound handed to the encoder, `null` for stills and GIF, task 0611 B3) or `{ kind: "failed", error: ExportErrorKind, media?, keptPath?, detail }` |
| `transcription-report` | `{ jobId, track?, captions, language }` | Once per successful transcription, just before its `job-finished`; `track` is `null` when nothing was recognised |
| `silence-analysis-report` | `{ jobId, track, suggestedThresholdDb }` | Once per successful silence analysis, just before its `job-finished` |
| `highlights-added-report` | `{ jobId, clips, withoutSubject }` | Once per successful `startAddingHighlights`, just before its `job-finished`; `clips` in the order of the request's ranges, `withoutSubject` only with `vertical` |
| `beat-detection-report` | `{ jobId, clip, beats, bpm? }` | Once per successful beat detection, just before its `job-finished`; `beats` 0 = no steady beat, nothing changed |
| `audio-sync-report` | `{ jobId, synced, unmatched, trimmed, drift }` | Once per successful sync by audio, just before its `job-finished`; clip ids that matched and that did not, how many lost their beginning at the timeline's start, and how far the clocks drift apart (flicks) |
| `archive-report` | `{ jobId, path, missing }` | Once per successful archive, just before its `job-finished`; `path` is the new project file, `missing` the names of files that were not there to copy |
| `text-to-speech-report` | `{ jobId, clips, skipped, overlapping }` | Once per successful text to speech, just before its `job-finished`; `skipped`: texts blank or deleted meanwhile; `overlapping`: lines that sound into the next one |
| `face-blur-report` | `{ jobId, clip, effects, skipped }` | Once per successful face blur, just before its `job-finished`; `effects` are the added instance ids in stack order (empty: no face found, nothing added); `skipped` counts faces over the cap of 8 |
| `object-tracking-report` | `{ jobId, clip, region?, coveredStart?, coveredEnd?, partial, failure? }` | Once per successful tracking run, just before its `job-finished`; `region` is the stored region, `coveredStart..coveredEnd` the timeline span of `clip` it covers, `partial` = lost before at least one end of the clip; with nothing stored `failure` is `noDetail` (a box without texture) or `lostAtStart` |
| `update-progress` | `{ state: "downloading", downloaded, total? }` \| `{ state: "ready" }` \| `{ state: "failed", error }` | During an `installUpdate` download, ≤ 10 Hz; byte counts are decimal strings; exactly one `ready` or `failed` per download |
| `preview-layout` | `PreviewLayout { canvasRect, layers, handles, mask, region }` (§4.7) | Task 0360. From the render thread, only while paused: after a present whose layout differs from the last one emitted (so at most once per composite, only on change), and again on the first paused frame after playback. Never during playback |
| `preview-pointer` | `PreviewPointer { kind, x, y, button, buttons, ctrl, shift, alt, meta, deltaY }` | ADR-0005 amendment 2026-12-15, Windows only. From the preview window's procedure (main thread), one per mouse message over the native preview, not coalesced. `kind` is `down` / `move` / `up` / `cancel` / `wheel` / `dblclick`; `x`, `y` in preview-window pixels (§4.7), outside the window while the mouse is captured (from the first `down` to the `up` that leaves no button held); `button` 0 left, 1 middle, 2 right; `buttons` after the message, DOM bits (1 left, 2 right, 4 middle); `deltaY` for `wheel` in DOM sign, 100 per notch. A left double click is `down`, `up`, `dblclick`; a capture lost any other way (hidden preview, another window, app deactivated) is `cancel`. The window never takes keyboard focus. The UI re-dispatches each as a DOM event on the preview slot |
| `playback-tick` | `PlaybackTick { time, state, rate, looping, seek, droppedFrames, target }` | From the render thread: at most 60 Hz while playing, and once after every play, pause, shuttle, seek, step, loop toggle, target change, preroll end, end of playback, project replacement and audio device loss (not after a skim change) |
| `loudness-report` | `{ jobId, measurement: LoudnessMeasurement }` | Once per successful `measureLoudness`, just before its `job-finished`. `LoudnessMeasurement { integrated?, range?, truePeak?, maxMomentary?, maxShortTerm?, target, suggestedMasterVolume?, revision }`: LUFS / LU / dBTP, `null` = not measurable (silence or below −70 LUFS); `target` = −14 (YouTube); `suggestedMasterVolume` = the master volume that reaches the target (0..=4), `null` within 1 LU; `revision` = the `ProjectState.revision` measured (task 0611 B3) |
| `sound-job-report` | `{ jobId, changed, skipped, limited, integrated? }` | Once per successful normalising or noise job (4.6f), just before its `job-finished`: counts of clips changed, without anything to measure, and stopped at the top of the volume range; `integrated` = the timeline's loudness after normalising it (task 0730) |
| `audio-levels` | `AudioLevels { master: StereoLevel { left, right }, reduction, loudness?, tracks: TrackLevel { track, peak }[] }` | From the render thread's tick reporter: at most 30 Hz while playing at 1x, levels of what the audio clock says is audible (linear, 1.0 = 0 dBFS; master after the master volume and the limiter, before the clamp, task 0611; `reduction` the limiter's largest gain reduction in the window, dB ≥ 0; listed tracks had a sounding voice, at most 32); `loudness` = `LiveLoudness { momentary?, shortTerm?, integrated?, truePeak? }`, the newest reading (10 Hz) audible in the window, else `null` (keep the last; integrated and true peak restart with each play or seek, task 0611 B3); once with zeros, no tracks and no loudness when playback stops. Never while paused, scrubbing or shuttling (task 0610 B2) |
| `recorder-status` | `RecorderStatus { state: monitoring \| recording \| closed, peak, recorded: Time, problem: deviceLost \| writeFailed \| droppedAudio \| null }` | From the `audio-recorder` thread while a recorder is open: at most 30 Hz and on every state change (`peak` = mono input peak since the last event, linear; `recorded` = take length so far). `closed` once on `closeRecorder` or after a lost device (an active take is then kept and added as on Stop). `problem` is sticky until the next take (task 0610 B4) |
| `mcp-status-changed` | `McpStatus` | The MCP bridge started, stopped or failed (start-up, `setMcpEnabled`, a listen error) |

`quit-requested` and `confirmClose` are one protocol: the window's `CloseRequested` handler closes a
clean project with no export immediately; otherwise it cancels the close and emits the event with
`unsaved` and `exporting`. The UI asks (Save / Don't save / Cancel; "An export is running. Cancel
it and quit?"), cancels the export with `cancelJob` and waits for its `job-finished` (at most 2 s),
then calls `confirmClose`, which also cancels a still running export
([04](04-persistence-and-lifecycle.md) §11).

`ExportErrorKind` keys (export.md §5.3): `mediaOffline` and `decodeFailed` (with `media`),
`noEncoder`, `encoderFailed` (after the first packet, or the explicitly chosen encoder),
`diskFull` (`ENOSPC` or free space below 64 MiB), `writeFailed` (with `keptPath` when the finished
file could not be renamed), `gpu`, `cutoutMissing` (a prepared cutout was deleted or damaged meanwhile), `coverFailed` (the cover image could not be read or decoded;
in `exportPreparing`), `internal`. A failed export's `job-finished` is `Err` with
`io` for `diskFull` and `writeFailed`, `internal` otherwise; the UI words the error from the
report. A `mediaOffline` failure also marks the media offline (`project-changed`).

## 7. View types

`ipc/types.rs` mirrors the model but is not the model ([02](02-domain-model.md) §9):

| View | Extra over the model | Deliberately absent |
|---|---|---|
| `ProjectView` | `openCompounds` (`{ clip, name }[]`, outermost first; empty = the main timeline): while it is not empty, `tracks`, `mainTrack`, `magnetic`, `markers` and `duration` are the open compound's; `duration` (also carries `masterVolume`, task 0610, and `masterLimiter`, task 0611); `metadata: MetadataView` (task 0990): the project's YouTube texts, `uploadText` and `issues`, also inside a compound; `frameRateMismatch?: FrameRate` (task 1003): the rate of most of the footage of the whole project when it does not suit `settings.frameRate` | `schemaVersion` |
| `TrackView` | `audio` (the mixer strip, task 0730; absent while neutral) | — |
| `ClipView` | `speedCurve` (absent for a constant speed; task 0640): `points` of the visible window for the editor and `map` (clip offset → media time, 8 entries per piece, linear between) for drawing; `source` is a view enum (`ClipSourceView`, exported as `ClipSource`) without the raw curve; its `compound` variant (task 0640) has `sourceIn`, `speed`, `reverse`, `contentDuration` and `clipCount`, never the clips inside; `sourceDuration` (trim limit: the media, or the content of a compound); `effects[].missing` (task 0540); `transition` (`TransitionView` with `missing`) and `handles` (video-track clips; task 0550) | — |
| `LutView` | `missing` (the file did not read or parse this session) | `relative` path |
| `MediaView` | `fileName`, `displayWidth/Height` (upright), `status`, `usedBy`, `previewVersion`, `filmstrip` | `fingerprint`, `size`, `modified`, `relative` path |
| `HistoryState` | `entries`, `current` for the history panel | command payloads |

`MediaView.status` is `online`, `offline` or `changed`, set by the background media check
([06](06-media-pipeline.md) §9). `MediaView.previewVersion` is the cache-busting key for `media://`
URLs ([06](06-media-pipeline.md) §5). `ClipView.visual` / `.audio` are `null` exactly where the model
has `None`.

## 8. Jobs

Long work is a job, not a blocking command: `importMedia`, `relinkMedia`, `relinkMediaFolder`,
`extractAudio`, `stopRecording`, `measureLoudness` return a
`JobId` immediately, and the UI tracks it through `job-progress` / `job-finished`.

- A job runs on a pool of `clamp(cores/4, 1, 3)` workers, with `Interactive` and `Background`
  priorities (imports and relinks are interactive; preview generation and media checks are
  background). Jobs that would hold a worker for seconds or minutes start with
  `JobManager::start_long` in the lane of their `JobKind`, registered in the same map, so progress,
  `cancel_job` and `job-finished` are the same:
  - *own* lane (video and audio export, the encoder probe, transcription, silence analysis, beat
    detection, sync by audio, text to speech, face blur, object tracking, scene detection, stabilisation, reframe, cutouts): a named thread, one job per kind at a time, the next one queued;
  - *derived* lane (`proxy`, [06](06-media-pipeline.md) §6.2; `renderCache`, [07](07-preview-and-render.md) §4.4): one below-normal thread for
    both, what the user asked for first, then proxies before rendered previews.
- **Holds** (`JobManager::hold`): playback, a video export, a voiceover take, GPU memory pressure
  ([07](07-preview-and-render.md) §4.3) and 1 s after every edit, seek, skim or gesture step keep the derived lane from starting a job, and stop a running one (a `cutout` job too) at
  its next `JobContext::checkpoint` (state `paused`). It goes on when no reason is left; cancel and
  shutdown wake it. Playback alone also holds the pool's background queue.
- A `JobRequest` may carry a key: an unfinished, not cancelled job of the same kind and key is
  returned instead of a second one.
- Kinds that answer `busy` (captions, silence analysis, beat detection, sync by audio, sound jobs, face blur, tracking, scene detection, stabilisation, reframe, highlights, auto edit, cutouts, export) keep the running id in a `JobSlot`;
  the job body owns its `SlotToken`, so the slot is free however the job ends.
- `JobKind` says what a job is for and never changes; `JobState` is `queued`, `running` or `paused`.
  `mediaCheck` and `encoderProbe` are not listed. A `JobRequest::quiet` job is listed only once it
  finds something to do or the user asks for it (`renderCache`, which also just looks).
- `JobStage` is a stable key: `probing`, `generatingPreviews`, `checkingMedia`, `searchingFolder`,
  `probingEncoders`, `exportPreparing`, `exportEncoding`, `exportFinalizing`, `downloadingModel`,
  `extractingAudio`, `transcribing`, `detectingFaces`, `trackingObject`, `measuringLoudness`,
  `aligningTake`, `makingProxy`, `renderingPreview`, `analysingSpeech`, `synthesisingSpeech`,
  `analysingNoise`, `detectingScenes`, `analyzingMotion`, `findingSubject`, `cuttingOut`, `ratingMoments`. A job may change its
  stage while it runs (`JobContext::set_stage`); the next `job-progress` carries the new stage even
  if the progress did not move.
- `progress` is `null` until the total is known (folder walking) and `0..=1` afterwards.
- `cancel_job` sets a flag; the job checks it between files and finishes with `cancelled`. An own or
  derived job that has not started finishes at once; a queued pool job when its first task runs.
- A job that changes the model (an import finishing, a relink) goes through `JobHost::edit`, which
  waits for an open gesture to close (`edit_when_idle`, 50 ms retries) and then runs the normal
  command path ([03](03-edit-model.md) §4).
- A job that edits clips (captions, text to speech, face blur, object tracking, the motion analyses, a voiceover) takes `AppState::open_timeline()`
  when it starts and finishes in `edit_timeline_when_idle`, so its edit lands in the compound clip it
  started in, wherever the user is by then. If the project was replaced or the compound is gone, there
  is no edit (a voiceover fails and its file stays on disk).
- Export and loudness jobs cover the whole project (`root_at_revision`).

`MediaFileResult` is per input file, in input order:

| `outcome.kind` | Meaning |
|---|---|
| `added` | A new asset (`media`) |
| `relinked` | The asset now points at this file |
| `alreadyImported` | Same fingerprint already in the project (or earlier in this import) |
| `fingerprintMismatch` | Relink without `allowMismatch`: ask, then retry |
| `notFound` | A folder search found no file with the missing asset's content |
| `failed` | `error: MediaErrorKind` (`fileNotFound`, `accessDenied`, `unsupportedPath`, `unsupportedFormat`, `unsupportedCodec`, `damaged`, `tooManyFiles`, `kindMismatch`) |

## 9. Adding a command

1. Write the `#[tauri::command]` function in `src-tauri/src/ipc/commands.rs` with a doc comment that
   states the arguments, the return value and every `IpcError.kind` it can produce.
2. Add it to `collect_commands![…]` in `lib.rs`.
3. If it changes the model, run the change through `state.edit` / `Document`; never mutate a project
   in the handler ([03](03-edit-model.md) §1).
4. `pnpm bindings` and commit `ui/src/bindings.ts`.
5. Tell the frontend what changed (CLAUDE.md sequencing gate). The frontend then builds against the
   new generated types, not against hand-written ones.
6. If it is a new **kind** string, add its translation key to `ui/src/i18n` in the same change.

## Links

- [ADR-0003 — IPC conventions](../adr/0003-ipc-conventions.md): stable keys, big integers, events
- [ADR-0006 — Edit transactions](../adr/0006-edit-transactions.md): `EditPhase` on the wire
- [02 — Domain model](02-domain-model.md), [03 — Edit model](03-edit-model.md),
  [04 — Persistence and lifecycle](04-persistence-and-lifecycle.md),
  [06 — Media pipeline](06-media-pipeline.md)
- [diagrams/030 — Command and gesture](diagrams/030-command-and-gesture.md)
