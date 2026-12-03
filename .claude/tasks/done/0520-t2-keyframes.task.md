# Task 0520: Keyframes and easing

**Tier:** 2 · **Agents:** `backend`, `frontend` · **Depends on:** `0500`, `0350`
**Spec:** `docs/feature-catalog.md` (feature IDs below), `docs/adr/`, `docs/design/`, `CLAUDE.md`
**Design:** `docs/design/effects.md` §2 (keyframe UX), §4.3 (evaluation, easing, retime), §4.4 (commands), §5.6 (mixer), §6 (`evaluate_clip`, `set_clip_property` with `at`)

## Status (2026-12-03)

**Done (2026-12-03): backend and frontend.** Frontend commit on `main`: see the commit `feat(ui): keyframe toggles, timeline diamonds, easing editor (task 0520 frontend)`. Not manually tested in `pnpm dev`. Still partial: F2.54 (no volume rubber band), F2.55 (waits for filters/effects, 0540/0570), F2.56 (waits for masks, 0560).

- Backend commit on `main`: `0b45636` (feat: keyframes and easing in the model, plan, mixer and IPC).
  Details and deviations: `docs/design/effects.md` "As built" (0520).
- Schema 8 (`project-v8.json`); keyframe errors map to `invalidEdit`.
- Existing UI calls pass `at: null` to `setClipProperty` (static value) until the keyframe UI exists.

**IPC the frontend must use** (`ui/src/bindings.ts`):

- `setClipProperty(clips, value, at: Time | null, phase)`: `at` = playhead sets or creates the
  keyframe on an animated property; `null` sets the static value; `at` outside a keyframed clip is
  `invalidEdit`.
- `toggleKeyframe(targets: AnimRef[], at: Time)`
- `moveKeyframes(keys: KeyframeRef[], offset: Time, phase: EditPhase)` (gesture)
- `setKeyframeEasing(keys: KeyframeRef[], easing: Easing)`
- `removeKeyframes(keys: KeyframeRef[])`
- `clearAnimation(targets: AnimRef[], at: Time)`
- `evaluateClip(clip, at) -> { visual: VisualValues | null; volume: number | null }`
  (`VisualValues = { position, scale, rotation, opacity, crop }`); call at most once per animation
  frame while paused or scrubbing, about every 100 ms while playing.
- Types: `AnimRef = { clip, target: AnimTarget }`, `AnimTarget = { kind: "clip"; property:
  ClipPropertyKey }`, `KeyframeRef = { clip, target, time }`; `Easing` gains
  `{ bezier: { x1, y1, x2, y2 } }`. No new events.
- `PreviewLayout.motionPath`: the native overlay already draws the motion path.

**Frontend (done, kept for reference):** keyframe toggle next to every animatable property, previous/next
navigation, diamonds on clips with drag-to-retime, easing presets and a Bézier graph editor,
inspector values from `evaluateClip`; then the manual check in `pnpm dev` and the catalog rows
F2.53–F2.61 (now `partial`).

## Why

Keyframes unlock motion for every property; masks/filters later reuse it.

## Features

These rows have not been audited yet (`?`). First check the code, set each row's status in the
catalog, and drop anything already `done` from the scope.

- [x] `F2.53` Keyframes on transform and opacity — *done*
- [ ] `F2.54` Keyframes on volume — *partial*
- [ ] `F2.55` Keyframes on filter intensity, adjustments and effect parameters — *partial*
- [ ] `F2.56` Keyframes on mask and crop — *partial*
- [x] `F2.57` Add/remove keyframe at playhead; previous/next keyframe navigation — *done*
- [x] `F2.58` Keyframe markers on the clip in the timeline; drag to retime — *done*
- [x] `F2.59` Easing: linear, ease in, ease out, ease in-out, hold — *done*
- [x] `F2.60` Custom Bézier easing / graph editor — *done*
- [x] `F2.61` Motion path shown in the preview — *done*

## Scope

- **backend:** `Animated::at` interpolation with `Interpolate` and `Easing::Bezier` (schema bump), retime/split boundary keyframes and speed scaling, keyframe commands (`toggle_keyframe`, `move_keyframes`, `set_keyframe_easing`, `remove_keyframes`, `clear_animation`), `set_clip_property` gains `at`, `evaluate_clip` for the inspector, mixer cut points for keyframed volume.
- **frontend:** keyframe toggle next to every animatable property, prev/next navigation, diamonds on clips with drag-to-retime, easing presets and a Bézier graph editor, motion path in the preview.
- F2.55/F2.56 apply as filters and masks land (tasks 0540, 0560): the mechanism must make them work without extra model changes.

## Done when

- animating position + opacity + volume renders identically in preview and export
- every feature above works end-to-end in `pnpm dev` and has tests (`app-core` unit/property tests for commands, Vitest for UI logic, golden frames for rendering)
- each row above is updated in `docs/feature-catalog.md` (status + short evidence note); partial rows say what is missing
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `CLAUDE.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets)
