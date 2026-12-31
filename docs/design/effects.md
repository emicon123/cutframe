# Design: effects as data, keyframes, transitions and track segments

- **Status:** Proposed (task 0500). Implemented by tasks 0510 (text clips), 0520 (keyframes),
  0530 (library browser), 0540 (filters, adjustments, adjustment segments), 0550 (transitions),
  0570 (video effects, effect segments), 0580 (clip animations) and 0710 (caption tracks). After
  implementation this file is a record, not a spec.
- **Date:** 2026-11-29
- **Decision record:** ADR-0008 (packages, references by id + version, migrations, missing
  effects, package text).
- **Features:** none directly. Unblocks F2.01-F2.13 (text, 0510), F2.21-F2.27 (transitions),
  F2.28-F2.43 (filters, adjustments, effects), F2.44-F2.47 (library), F2.48-F2.52 (animations),
  F2.53-F2.61 (keyframes) and F3.01-F3.06 (captions, 0710).
- **Builds on:** ADR-0002 §6, ADR-0003, ADR-0006, `render-graph.md` §4 (plan and compositor; §4.4
  said where these features slot in), `timeline-editing.md` §3.6 (`Animated<T>`),
  `clip-speed-audio.md` §3.2 (source mapping), `preview-manipulation.md` (handles on
  `LayerPlan::visible_quad`), `playback.md` §6.3 and `09-audio-and-playback.md` (the mixer),
  `export.md` (`OfflineRenderer`). Review finding F18.

## Decisions

| Topic | Decision | Rejected (why) |
|---|---|---|
| Package | `effects/<id>/effect.json` + optional `shader.wgsl` + `preview.png`, bundled as Tauri resources, loaded once into an immutable `EffectCatalog` (ADR-0008) | Effects in Rust code (breaks rule 5); user-installed packages (out of scope) |
| Kinds | `filter` (a look, one per clip), `adjust` (the adjustment set, one per clip), `effect` (stackable), `transition`, `animation` (in / out / combo motion) | One generic kind (the library and the "one filter per clip" rule need the distinction) |
| Shader contract | The package writes `fn fx_main(uv) -> vec4<f32>` (and optional extra pass functions); the engine prepends a generated prelude (bindings, `FxFrame`, generated `Params` struct, helpers) and supplies the vertex stage and the `mix` blend | Packages writing full pipelines (bindings would drift); a node-graph language (YAGNI) |
| Units | Distances are fractions of the input height; time is clip-local seconds (`f32`, shader only); randomness only from `fx.seed` and `fx.frame` | Pixels (preview quality would change the look); wall-clock time (breaks export determinism) |
| Clip effects | `Clip.effects: Vec<EffectInstance>` applied in source space, between source convert and the layer pass | Canvas-space clip effects (a shake or a mirror would not move with a scaled PiP) |
| Segments | An **adjustment clip** (`ClipSource::Adjustment`) on a new `TrackKind::Adjustment` overlay track runs its stack over the canvas composited so far: it affects every track below it, for its duration. Filter segments and effect segments are both adjustment clips | Effects on the track header (no duration); adjustment clips on video tracks (mixed tracks confuse the UI and validation) |
| Transitions | Stored on the left clip (`Clip.transition`), centred on the cut, using media beyond the cut (handles); where the media ends, the edge frame is held. The timeline does not change length | Overlapping clips (breaks the no-overlap invariant); shrinking to the available handle (a full-length phone clip would get no transition) |
| Keyframes | The existing `Animated<T>` with `Keyframe { time, value, easing }`; `Animated::at` interpolates in `app-core`; the render plan and the mixer both call it | Keyframe evaluation in the engine or the UI (two implementations) |
| Easing | `Linear`, `EaseIn`, `EaseOut`, `EaseInOut`, `Hold` (existing) + `Bezier { x1, y1, x2, y2 }` (F2.60); the named curves are the CSS cubic-bezier constants | Spring or bounce presets (an animation package can author them as keyframes) |
| Animations | Per-clip slots `in`, `out`, `combo`, each an `animation` package + duration; package motion curves are **modifiers** applied on top of the clip's own (keyframed) properties | Writing generated keyframes into the clip (collides with the user's keyframes and with trims) |
| Text | `ClipSource::Text { content, style }` on text tracks; drawn as a layer content kind, so effects, animations and keyframes apply unchanged | A text-specific pipeline |
| Captions | `TrackKind::Caption` holding text clips with optional word timings; batch styling is one batch over the track's clips; karaoke is a per-word fill override in the text renderer | Track-level shared style (a second styling path); depending on rich text (0590) |

## 1. Goal and non-goals

Afterwards the user can drop a filter, effect, transition or animation from one library onto a
clip, a cut or an empty track area; stack, reorder and disable effects; turn any animatable
property (transform, opacity, crop, volume, effect parameters, filter intensity) into keyframes
with easing; and put adjustment segments above tracks. Text clips and caption tracks use the same
layer, effect, animation and keyframe machinery. Preview and export render the same pixels, and
the mixer evaluates volume keyframes for playback and export alike.

**Non-goals:** user-installed or downloadable effect packages; audio effects (EQ, noise reduction,
0730: Rust DSP, not shaders); spatial Bézier motion paths (position interpolates per component;
F2.61 draws the resulting path); audio crossfades under transitions; blend modes and masks
(0560 adds them to the layer pass described here); per-character text styling and text templates
(0590); linear-light compositing (0750); animated text style values (font size, colour) in
0510; an effect node graph.

## 2. User flow

- **Library** (0530): one panel with tabs Filters, Adjust, Effects, Transitions, Animations (and
  Text styles later). Each tab has categories, search, favourites; a tile shows the preview strip's
  first frame and animates on hover. Drag targets: a clip (filter, effect, animation), a cut
  between two adjacent clips (transition), empty space on a track or above the top track
  (adjustment segment with that filter or effect). Clicking a tile with clips selected applies it
  to the selection. One drop or click = one undo step.
- **Inspector:** a clip's tabs gain Filter (one filter + intensity), Adjust (sliders of the
  `adjust` package), Effects (the stack: reorder by drag, eye toggle, remove, parameters),
  Animation (in / out / combo with duration) and, on a cut, Transition (duration, parameters,
  "apply to all cuts"). Parameter widgets come from manifest UI hints. Sliders are gestures
  (ADR-0006): one history entry per drag.
- **Keyframes** (0520): a diamond button beside every animatable property. Off = static. Clicking
  it at the playhead adds a keyframe with the current value; once a property has keyframes, any
  change at the playhead writes a keyframe there (creating one if needed). The diamond is filled on
  a keyframe, hollow between keyframes. Previous/next keyframe buttons and `Alt+[` / `Alt+]` move
  the playhead to the selected clip's previous/next keyframe of any property. Diamonds on the
  timeline clip can be dragged to retime (one gesture), right-click sets easing or deletes.
  "Remove animation" on a property drops its keyframes and keeps the value at the playhead.
- **Transition duration:** drag the transition's edges on the timeline (gesture). The part of the
  window not covered by source media shows a hatched band (the held frame).
- **Undo:** every action above is one history entry; label keys are in §4.4.

```mermaid
stateDiagram-v2
  [*] --> Static
  Static --> Animated: toggle keyframe at playhead
  Animated --> Animated: set value at playhead writes or updates a keyframe
  Animated --> Animated: toggle at a keyframe removes it while others remain
  Animated --> Static: remove the last keyframe or remove animation
  Static --> Static: set value changes the static value
```

## 3. Packages and the catalog

### 3.1 Layout and loading

```
effects/
  cross-dissolve/  effect.json  shader.wgsl  preview.png
  adjust/          effect.json  shader.wgsl  preview.png
  zoom-in/         effect.json  preview.png            (animation without a shader)
crates/engine/tests/golden/effects/<id>.png             (golden reference per package)
```

`src-tauri` resolves the resource directory (`BaseDirectory::Resource`, `effects/`), or the
repository's `effects/` in dev and tests, reads every `<id>/effect.json` and `shader.wgsl` as text
and calls `EffectCatalog::from_packages(Vec<PackageSource>)` once at start-up, before the first
`get_project`. Reading 50-100 small files takes a few milliseconds during set-up, before the event loop
runs; if it ever exceeds 20 ms it moves to a start-up thread that the first `list_effects` and the
first project load wait for. The catalog is an
`Arc<EffectCatalog>` in `AppState` and is handed to the engine with the `GpuContext`.

### 3.2 `effect.json` schema

```jsonc
{
  "id": "gaussian-blur",            // == folder name, kebab-case, never reused
  "version": 2,                     // positive integer, ADR-0008 §5
  "kind": "effect",                 // filter | adjust | effect | transition | animation
  "category": "blur",               // fixed key per kind (§9.1)
  "name": { "en": "Blur", "pl": "Rozmycie" },
  "description": { "en": "Softens the picture." },   // optional
  "tags": { "en": ["soft", "defocus"] },             // optional, search only
  "hidden": false,                  // true: not listed in the library (e.g. internal helpers)
  "pad": 0.0,                       // optional, 0..=0.5: may draw outside the input by this
                                    // fraction of the input height on each side (glow, shadow)
  "mix": true,                      // optional, default true: the engine blends output with input
                                    // by the instance's mix (filter intensity); transitions ignore it
  "passes": [                       // optional; default one pass "fx_main" at scale 1
    { "entry": "blur_h", "scale": 0.5 },
    { "entry": "blur_v", "scale": 0.5 },
    { "entry": "fx_main" }
  ],
  "params": [
    { "id": "radius", "type": "float", "default": 0.02, "min": 0.0, "max": 0.2,
      "step": 0.001, "unit": "fraction", "ui": "slider",
      "name": { "en": "Radius", "pl": "Promień" } },
    { "id": "center", "type": "point", "default": { "x": 0.5, "y": 0.5 },
      "name": { "en": "Centre" } },
    { "id": "tint", "type": "color", "default": "#ffffffff", "name": { "en": "Tint" } },
    { "id": "mode", "type": "choice", "default": "soft",
      "options": [ { "id": "soft", "name": { "en": "Soft" } },
                   { "id": "hard", "name": { "en": "Hard" } } ],
      "name": { "en": "Mode" } },
    { "id": "segments", "type": "int", "default": 6, "min": 2, "max": 16, "name": { "en": "Segments" } },
    { "id": "invert", "type": "bool", "default": false, "name": { "en": "Invert" } }
  ],
  "migrations": [
    { "from": 1, "rename": { "amount": "radius" }, "remove": ["quality"],
      "setIfAbsent": { "radius": 0.05 } }           // v1 default was 0.05
  ],
  "transition": { "defaultDurationMs": 500 },        // kind transition only
  "animation": {                                     // kind animation only
    "slots": ["in"],                                 // subset of in | out | combo
    "defaultDurationMs": 500,
    "loop": false,                                   // combo only: repeat every duration
    "motion": {                                      // all optional; progress p in 0..=1
      "opacity":  [ { "p": 0, "v": 0 }, { "p": 1, "v": 1, "easing": "easeOut" } ],
      "scale":    [ { "p": 0, "v": { "x": 0.8, "y": 0.8 } }, { "p": 1, "v": { "x": 1, "y": 1 }, "easing": "easeOut" } ],
      "position": [ ... ],                           // added offset, canvas widths / heights
      "rotation": [ ... ]                            // added degrees
    }
  }
}
```

Rules (checked by `EffectManifest::parse`, which returns a typed error naming the field):

- **Parameter types** and their stored value (`ParamValue`) and uniform type:

  | `type` | Stored value | Animatable | WGSL in `Params` | Extra fields |
  |---|---|---|---|---|
  | `float` | number | yes | `f32` | `min`, `max`, `step?`, `unit?` (`none`, `fraction`, `percent`, `degrees`, `seconds`), `ui?` (`slider`, `angle`) |
  | `int` | whole number | yes (rounded to nearest after interpolation) | `i32` | `min`, `max` |
  | `bool` | boolean | no | `u32` (0 / 1) | |
  | `choice` | option id (kebab-case string) | no | `u32` (option index) | `options` (1..=32) |
  | `color` | `"#rrggbbaa"` (`Rgba8`, straight alpha) | yes (per channel) | `vec4<f32>` straight R'G'B'A 0..=1 | |
  | `point` | `{ "x", "y" }` in input UV (0..=1, may leave it) | yes | `vec2<f32>` | |

  The engine converts nothing else: `degrees` arrive as degrees, `percent` as the stored number.
  `unit` is a display hint for the UI only.
- Parameter ids are camelCase ASCII, unique, at most 64 params (0760; a `curve` type came with it, `curves-hsl.md` §3); `mix` and names starting with
  `fx` are reserved. Defaults are inside the range.
- `version` > 1 requires one migration step for every `from` in `1..version`. Steps apply in order:
  `rename`, then `remove`, then `setIfAbsent`. A migrated value that no longer fits the manifest
  makes the instance `missing` (ADR-0008 §6), never a load error.
- A `filter`, `adjust`, `effect` or `transition` needs `shader.wgsl`; an `animation` may have one
  (applied as the last clip effect while its window is active, `fx.progress` = p).
- `passes`: 1..=4 entries, `scale` in `{1, 0.5, 0.25}`; the last pass is the output and is always
  at scale 1.
- Category keys are listed in §9.1; an unknown key makes the package fail to load (a test
  catches it).

### 3.3 `app-core` types

```rust
// crates/app-core/src/effects.rs (new). Pure: parse from &str, no I/O.

/// Kebab-case id of a package, ≤ 64 bytes. Serialized as a string.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(try_from = "String", into = "String")]
pub struct EffectId(String);

/// What a project stores to name an effect (ADR-0002 §6).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct EffectRef { pub id: EffectId, pub version: u32 }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum EffectKind { Filter, Adjust, Effect, Transition, Animation }

/// A parameter value. Untagged; the manifest decides which variant is valid. Order matters for
/// deserialization: choice ids are kebab-case and never parse as a colour.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(untagged)]
pub enum ParamValue { Bool(bool), Number(f32), Color(Rgba8), Point(Vec2), Choice(String) }

pub type LocalizedText = BTreeMap<String, String>; // "en" required

pub struct EffectManifest { /* the parsed effect.json, with typed ParamSpec list */ }
pub struct EffectCatalog { /* BTreeMap<EffectId, Package { manifest, shader: Option<Arc<str>> }> */ }

impl EffectCatalog {
    pub fn from_packages(sources: Vec<PackageSource>) -> (Self, Vec<PackageError>);
    pub fn get(&self, id: &EffectId) -> Option<&EffectManifest>;
    /// `Ok` when `instance` can be rendered as stored (known id, same version, values fit).
    pub fn check(&self, effect: &EffectRef, params: &ParamMap) -> Result<(), EffectIssue>;
    /// Runs the migration steps of every instance in `project` whose version is older than the
    /// package's. Returns whether anything changed (for the backup rule, ADR-0008 §5).
    pub fn migrate(&self, project: &mut Project) -> bool;
}
```

`serialization::load_project(json)` stays catalog-free; `src-tauri` calls
`catalog.migrate(&mut project)` right after it and before the project is shown, then validates
again (structure only).

## 4. Model changes (`app-core`)

### 4.1 Overview

```mermaid
flowchart LR
  track["Track: video, text, caption, adjustment, audio"] --> clip["Clip"]
  clip --> source["ClipSource: media, freeze, color, text, adjustment"]
  clip --> visual["VisualProps: Animated position, scale, rotation, opacity, crop"]
  clip --> audio["AudioProps: Animated volume"]
  clip --> stack["effects: Vec of EffectInstance"]
  clip --> trans["transition: Option of Transition, into the next clip"]
  clip --> anim["animations: in, out, combo"]
  stack --> eref["EffectRef: id + version"]
  trans --> eref
  anim --> eref
  stack --> params["params: name to Animated ParamValue, sparse"]
  source --> style["Text: content + TextStyle + words"]
```

### 4.2 New and changed types

```rust
// model.rs
pub enum TrackKind { Video, Audio, Text, Caption /* 0710 */, Adjustment /* 0540 or 0570 */ }

pub enum ClipSource {
    Media { .. }, Freeze { .. }, Color { .. },
    /// 0510 adds `style` (default style by migration); 0710 adds `words`.
    Text {
        content: String,
        style: TextStyle,
        /// Caption tracks only; omitted when empty. Clip-local, sorted, non-overlapping,
        /// inside 0..=duration; byte ranges on UTF-8 boundaries of `content`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        words: Vec<CaptionWord>,
    },
    /// An adjustment segment: draws nothing itself; its `effects` run over the canvas below.
    Adjustment {},
}

pub struct Clip {
    // existing fields ...
    /// Applied in order, first to last. Allowed on clips with `visual` and on adjustment clips.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<EffectInstance>,
    /// The transition from this clip into the next clip of the same track. Video-track clips only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition: Option<Transition>,
    /// Clips with `visual` only.
    #[serde(default, skip_serializing_if = "ClipAnimations::is_empty")]
    pub animations: ClipAnimations,
}

// effects.rs
id_type!(EffectInstanceId);   // UUID v7, unique within the project (own namespace)

pub struct EffectInstance {
    pub id: EffectInstanceId,
    pub effect: EffectRef,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
    /// 0..=1, how much of the effect's output replaces its input (filter intensity, F2.28).
    pub mix: Animated<f32>,
    /// Only the values that differ from the manifest default; absent = default.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, Animated<ParamValue>>,
}

pub struct Transition {
    pub effect: EffectRef,
    /// Whole window, centred on the cut: `a = duration / 2` before it, `duration - a` after it.
    pub duration: Time,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, ParamValue>,   // not animatable: progress drives a transition
}

pub struct ClipAnimations {
    pub r#in: Option<ClipAnimation>,
    pub out: Option<ClipAnimation>,
    pub combo: Option<ClipAnimation>,
}
pub struct ClipAnimation { pub effect: EffectRef, pub duration: Time }

// props.rs (0520)
pub enum Easing { Linear, EaseIn, EaseOut, EaseInOut, Hold,
                  Bezier { x1: f32, y1: f32, x2: f32, y2: f32 } }
```

`Easing` stays externally tagged, so the existing unit variants keep their JSON (`"easeIn"`) and
`Bezier` serializes as `{ "bezier": { "x1": .. } }`.

**Invariants added to `Project::validate`** (structure only, no catalog):

- `TrackKind::Adjustment` and `TrackKind::Caption` live in the overlay section; the main track
  stays `Video`. Adjustment clips only on adjustment tracks and only there; text clips on text and
  caption tracks; `words` non-empty only on caption tracks. Adjustment clips have
  `visual: None, audio: None`.
- Effect instance ids are unique in the project; `mix` values in `0..=1`; every number finite;
  keyframe lists as today (sorted, unique, inside `0..=duration`).
- `transition` only on clips of video tracks whose next clip on the track starts exactly at
  `end()`; `duration >= 2` project frames; for each clip the halves of its incoming and outgoing
  transitions fit: `in_after + out_before <= duration` (with `a`/`b` from the formula above).
- `ClipAnimation.duration > 0`; `combo` excludes `in` and `out`.
- `Easing::Bezier`: `x1`, `x2` in `0..=1`, `y1`, `y2` finite in `-1..=2`.

### 4.3 Keyframe evaluation (0520)

`Animated::at(local)` becomes the interpolation; it stays the single evaluation point:

- No keyframes: `value`. Before the first keyframe: its value; after the last: its value.
- Between `k[i]` and `k[i+1]`: `s = (local - t_i) / (t_{i+1} - t_i)` in `f64` from the integer
  flicks, `e = ease(k[i].easing, s)`, result `lerp(v_i, v_{i+1}, e)`; `Hold` keeps `v_i` until
  `t_{i+1}`. Lookup by binary search.
- Named curves are cubic Béziers `(x1, y1, x2, y2)`: `EaseIn` (0.42, 0, 1, 1), `EaseOut`
  (0, 0, 0.58, 1), `EaseInOut` (0.42, 0, 0.58, 1). `x(t) = s` is solved with 8 Newton steps and a
  bisection fallback in `f64`, so every machine gets the same value.
- `trait Interpolate: Clone { fn lerp(a: &Self, b: &Self, e: f64) -> Self }` for `f32`, `Vec2`,
  `CropInsets` (per component), `Rgba8` (per channel, rounded) and `ParamValue` (same variant:
  number, colour, point; anything else holds `a`). Rotation lerps raw degrees, so 0 to 720 spins
  twice.
- Overshooting curves can leave a property's range; consumers clamp: opacity and `mix` to
  `0..=1`, scale to `MIN_SCALE..=MAX_SCALE` in magnitude keeping the sign, volume to
  `0..=MAX_VOLUME`, effect numbers to the manifest range.
- **Evaluation time:** the render plan evaluates at the frame start `t_n - clip.start` (as today);
  the mixer at sample times (§5.6). Keyframe times written by commands are snapped to the project
  frame grid of the timeline (`at` quantised down to a frame start, minus `clip.start`).
- **Edits that retime** (`timeline::retime_keyframes`, extended to effect params and `mix`):
  a trim shifts keyframes and, where it drops keyframes on one side, inserts a keyframe at the new
  edge with the value `at` evaluated there, so the visible animation inside the clip is kept. A
  split inserts that boundary keyframe on both halves. A speed change scales keyframe offsets by
  `new_duration / old_duration` (rounded to flicks), keeping them on the same content.
- Removing the last keyframe sets `value` to that keyframe's value, so nothing jumps.

### 4.4 Commands

All are ordinary `Command`s, one history entry each; gesture-capable ones (G) take absolute values
(ADR-0006). `at` is a timeline time (the playhead). Every command fails on locked tracks with
`TrackLocked` and validates its result. Commands that take an `EffectId` get the manifest from the
catalog in the IPC handler and carry what they need (defaults, kind, animatable flags) so `apply`
stays catalog-free.

| Command | Label key | Task | G | Effect |
|---|---|---|---|---|
| `AddEffect { clips, effect, preset: Option<ParamMap>, index: Option<usize> }` | `addEffect` | 0540/0570 | | Appends (or inserts) a new instance on each clip that may hold effects. A `filter` or `adjust` replaces the clip's existing instance of that kind (one per clip) at its position. `preset` gives initial values (user presets F2.35, "apply to all" F2.33 copies the source instance's values). |
| `RemoveEffects { refs }` | `removeEffects` | 0540/0570 | | Removes instances. |
| `MoveEffect { clip, effect, index }` | `moveEffect` | 0570 | | Reorders within a stack (F2.41). |
| `SetEffectEnabled { refs, enabled }` | `setEffectEnabled` | 0570 | | Eye toggle. |
| `SetEffectParam { refs, param, value, at }` | `setEffectParam` | 0540/0570 | G | Sets a parameter (`param = "mix"` sets intensity). Static parameter: the value (stored sparse: setting the default removes the entry). Animated: writes the keyframe at `at`. Range-checked against the manifest by the handler. |
| `ResetEffect { refs }` | `resetEffect` | 0540/0570 | | Clears `params`, sets `mix` to 1, drops their keyframes. |
| `AddAdjustmentClip { track: Option<TrackId>, start, duration, effect, preset }` | `addAdjustmentClip` | 0540/0570 | | Creates an adjustment clip (on a new adjustment track at the top of the overlays when `track` is `None`) with one instance. Default duration `DEFAULT_COLOR_DURATION`. Moves, trims, splits, deletes and copies like any clip. |
| `SetTransition { clips, effect: Option<EffectId>, duration: Option<Time>, params: Option<ParamMap> }` | `setTransition` | 0550 | | On each listed left clip with an adjacent next clip: sets, replaces (keeps the duration unless given) or removes (`None`) the transition. Default duration from the manifest, clamped (§4.5). `params` replaces the parameters (sparse). "Apply to all cuts" (F2.25) passes every left clip of the track and the source's params (one history entry). |
| `SetTransitionDuration { clip, duration }` | `setTransitionDuration` | 0550 | G | Edge drag; clamped to the allowed range, snapped to frames. |
| `SetTransitionParam { clips, param, value }` | `setTransitionParam` | 0550 | G | |
| `SetClipAnimation { clips, slot, effect: Option<EffectId>, duration: Option<Time> }` | `setClipAnimation` | 0580 | | Sets or clears one slot; setting `combo` clears `in`/`out` and vice versa. |
| `SetClipAnimationDuration { clips, slot, duration }` | `setClipAnimationDuration` | 0580 | G | |
| `ToggleKeyframe { targets, at }` | `toggleKeyframe` | 0520 | | Per target: removes the keyframe at the snapped `at`, or adds one with the value evaluated there. Fails when `at` is outside a clip. |
| `MoveKeyframes { keys, offset }` | `moveKeyframes` | 0520 | G | Moves keyframes by `offset` from the gesture base, clamped into the clip; a collision with another keyframe of the same target fails (`InvalidEdit`, the UI keeps the last valid state). |
| `SetKeyframeEasing { keys, easing }` | `setKeyframeEasing` | 0520 | | |
| `RemoveKeyframes { keys }` | `removeKeyframes` | 0520 | | |
| `ClearAnimation { targets, at }` | `clearAnimation` | 0520 | | Drops a target's keyframes; `value` becomes the value at `at`. |
| `SetClipProperty` (changed) | `setClipProperty` | 0520 | G | Gains `at`: on a keyframed property it writes the keyframe at `at` (field variants such as `PositionX` change one field of the value evaluated there). Non-animatable keys (`flip`, `fit`, fades, `preservePitch`) ignore `at`. |
| `ResetClipProperties` (unchanged) | | | | Already drops keyframes of reset keys. |

Targets name what is animated:

```rust
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AnimTarget {
    /// position, scale, rotation, opacity, crop or volume; other keys fail with InvalidEdit.
    Clip { property: PropertyKey },
    /// A parameter of an instance on that clip; "mix" is the intensity. Added by whichever of
    /// 0540 / 0570 introduces `Clip.effects` (0520 may land first with `Clip` only).
    Effect { effect: EffectInstanceId, param: String },
}
pub struct AnimRef { pub clip: ClipId, pub target: AnimTarget }
pub struct KeyframeRef { pub clip: ClipId, pub target: AnimTarget, pub time: Time } // clip-local
pub struct EffectInstanceRef { pub clip: ClipId, pub effect: EffectInstanceId }
pub enum AnimationSlot { In, Out, Combo }
```

**Existing commands keep the new fields consistent** (done by the task that adds each field):
split copies effects (new instance ids on the right half) and animations (`in` stays left, `out`
goes right, `combo` on both), and gives the transition to the right half; paste and duplicate copy
effects and animations with new instance ids; every command that changes track contents ends with
`normalize_transitions`, which drops transitions whose cut no longer exists and shortens
transitions that no longer fit (§4.5), the way `normalize_links` cleans link groups.

### 4.5 Transition window and handles (F2.24)

With cut `c = left.end()`, `a = duration / 2`, `b = duration - a`, the window is `[c - a, c + b)`.

- **Allowed duration:** at least 2 project frames; at most what keeps both clips' halves inside
  them: `a <= left.duration - left_incoming_b` and `b <= right.duration - right_outgoing_a`.
  `SetTransition`, the duration gesture and `normalize_transitions` clamp to that; the default is
  the manifest's `defaultDurationMs` snapped to frames, clamped.
- **Handles:** inside the window the left clip continues past its end and the right clip starts
  before its start, both mapped through their own speed and direction:
  `Clip::handle_sample_time(t_n, frame)` extends `frame_sample_time` outside `start..end` and
  clamps to the media's range. Where the media ends (no handle), the clamp holds the edge frame:
  the transition still runs for its full duration, with a still for the missing part. Images,
  colour, text and freeze clips always have handles. `Clip::extend_room` already gives the
  available handle per edge; the timeline view gets it as `ClipView.handles` for the hatched band.
- **Properties** of each side are evaluated at its local time clamped to `0..=duration`
  (keyframes hold their edge values in the handle); animations do not run in the handle.
- **Audio** is not affected: each clip sounds only inside its own range.
- `progress = (t_n - (c - a)) / duration` in `0..1`, given to the shader as `fx.progress`.

### 4.6 Animations (0580)

For an animation of duration `d` in its slot: `in` runs over `[0, d_in)` of the clip, `out` over
`[D - d_out, D)`, `combo` over the whole clip (or repeats every `d` with `loop`). When
`d_in + d_out > D`, both are scaled by `D / (d_in + d_out)` at evaluation (validation never fails
because of a trim). The package's motion curves (keyframes over `p`, interpolated with the same
easing code as §4.3) give modifiers that compose with the clip's evaluated properties:
`position += m.position`, `scale *= m.scale` (per axis), `rotation += m.rotation`,
`opacity *= m.opacity`. An `out` animation is authored from "at rest" (`p = 0`) to "gone" (`p = 1`).
Ken Burns (F2.52) is a `combo` animation (slow scale and position); text in/out (F2.18) uses the
same slots.

### 4.7 Text clips (0510) and caption tracks (0710)

*(Note 2026-11-30, task 0710: the concrete caption model, commands, job and karaoke design are in
`docs/design/captions.md` and ADR-0011. Differences from the sketch below: `highlight` is a
`TextHighlight` with `enabled` / `box_enabled` flags instead of an `Option`, and word timings are
annotations that need not cover every word of the text.)*

*(Note 2026-11-29, task 0510: the concrete `TextStyle`, commands, IPC and raster design are in
`docs/design/text.md` and ADR-0009. Differences from the sketch below: sub-styles carry `enabled`
instead of being `Option`, `box_width` became `wrap` + `wrap_width`, decoration lengths are in em,
and adding text reuses `add_clips` with `NewClipSource::Text` and `Placement::Overlay`.)*

Text is a clip kind, not a pipeline: a text clip has `visual` (transform, opacity, crop ignored,
`fit` ignored) and may have effects, animations and keyframes like a video clip. 0510 fixes the
`TextStyle` fields with its own short ADR (shaping and rasterisation stack, system fonts); the
frame it must fit:

```rust
pub struct TextStyle {            // plain values in 0510; not animatable (non-goal §1)
    pub font: FontRef,            // family name + weight + italic; missing font -> fallback + badge
    pub size: f32,                // fraction of the canvas height, resolution independent
    pub fill: TextFill,           // Solid(Rgba8) | Gradient { from, to, angle } (F2.12)
    pub underline: bool, pub case: TextCase,
    pub align: TextAlign, pub letter_spacing: f32, pub line_spacing: f32,
    pub box_width: Option<f32>,   // canvas widths; Some = wrap inside this width (F2.03)
    pub stroke: Option<TextStroke>, pub shadow: Option<TextShadow>,
    pub background: Option<TextBackground>, pub glow: Option<TextGlow>,
    /// Caption tracks: style of the currently spoken word (F3.04). 0710 adds it.
    pub highlight: Option<WordHighlight>,   // { fill: Rgba8, background: Option<Rgba8> }
}
```

- **Layer:** the plan gets `LayerContent::Text(TextLayer)`; the engine shapes and rasterises the
  text into a premultiplied texture at the layer's on-canvas size in render pixels, cached by
  `(content, style, size, highlighted word)`. The layer's base rectangle is the laid-out text box
  (fit is not applied), so preview hit-testing and handles (`visible_quad`) work unchanged.
- **Inline editing (F2.02):** the DOM cannot draw over the native preview (ADR-0005). Double-click
  on a text layer in the preview opens a text field docked directly below the preview, focused,
  bound to the clip; typing is a gesture (`set_text` with `Update`, `Commit` on blur or Enter with
  Ctrl). The engine draws a caret-free live result. 0510 records this as the inline editor.
- **Caption tracks (0710):** `TrackKind::Caption` is an overlay track of text clips that may carry
  `words`. It is drawn like a text track, is the track SRT export reads, and is what the caption
  editor lists. Batch styling (F3.03) is one `set_text_style` call with every clip of the track
  (one history entry); new captions (transcription, import, split) copy the style of the clip they
  come from, or the style chosen in the caption dialog. Caption style presets in 0710 are a short
  list of `TextStyle` values shipped as data in the UI (`ui/src/features/captions/presets.ts`,
  values only, names in `ui/src/i18n`); 0590 later moves text presets into the library.
- **Karaoke (F3.04), the minimal per-word styling:** at render time the plan finds the word whose
  `start <= local < end` and passes its byte range with `highlight`. The text renderer applies a
  fill override (and an optional background rectangle) to that range only. Glyph positions do not
  change, so lines never reflow. No per-character style storage (that is 0590's F2.14).
- **Word timings on edits:** editing a caption's text keeps word times when the word count is
  unchanged (ranges recomputed), otherwise spreads the clip's duration over the new words by
  character count. Split at a word boundary partitions words; merge concatenates them. All in
  `app-core`.

## 5. Engine impact

### 5.1 Plan changes (`render/plan.rs`)

```rust
pub fn build_plan(project: &Project, catalog: &EffectCatalog, t: Time, render_size: (u32, u32))
    -> RenderPlan;

pub struct RenderPlan { /* unchanged fields */ pub items: Vec<PlanItem> /* replaces layers */ }

pub enum PlanItem {
    Layer(LayerPlan),
    /// Both sides are drawn into their own canvas-sized textures, then combined.
    Transition { from: LayerPlan, to: LayerPlan, pass: EffectPass },
    /// Runs over the canvas composited so far (adjustment clip).
    Adjustment { clip: ClipId, passes: Vec<EffectPass> },
}

pub struct LayerPlan {
    // existing: clip, content, transform, crop, opacity (now including animation modifiers)
    /// Enabled, available instances in stack order, then the animation shader if one is active.
    pub effects: Vec<EffectPass>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EffectPass {
    pub effect: EffectRef,
    /// The `Params` uniform bytes (§5.3), every value evaluated at the frame, defaults filled in.
    pub params: Vec<u8>,
    pub mix: f32,
    pub time: f32,       // clip-local seconds at t_n
    pub progress: f32,   // over the clip, the transition window or the animation window
    pub seed: u32,       // from the instance id: stable across sessions and exports
    pub frame: u32,      // project frames since the clip start
}

pub enum LayerContent { /* existing */ Text(TextLayer) /* 0510 */ Shape(ShapeStyle) /* 0600 */ }
```

`build_plan` stays pure and deterministic; missing or invalid instances are left out of
`effects` (bypass). The plan comparison (render on change, render-graph §7) still works because
`EffectPass` is plain data. `RenderPlan.layers` becoming `items` is an amendment of render-graph
§4.1; the preview's hit-testing iterates the layers inside items (a transition exposes the side
whose clip is selected).

### 5.2 Passes per frame

```mermaid
flowchart LR
  src["Source: convert pass, text raster or colour fill"] --> fx["Clip effect stack, in order, ping-pong textures at source size"]
  fx --> anim["Animation shader, if its window is active"]
  anim --> layer["Layer pass: crop, fit, transform with animation modifiers, opacity, premultiplied over"]
  layer --> canvas["Canvas Rgba16Float"]
  canvas --> adj["Adjustment item: copy canvas, run passes, write back"]
  adj --> canvas
  sideA["Transition side A to its own canvas-sized texture"] --> tr["Transition pass with fx.progress"]
  sideB["Transition side B to its own canvas-sized texture"] --> tr
  tr --> canvas
```

- **Clip effects** run in source space at the convert size (render-graph §4.2), so they move,
  scale and rotate with the clip; `pad > 0` enlarges the effect textures and the layer quad by that
  margin. Colour clips with effects are first filled into a texture of their on-canvas size.
- **Adjustment items** run in canvas space at the render size, over everything already drawn
  (background and the tracks below). A hidden adjustment track draws nothing.
- **Transitions** draw both sides fully (effects, layer pass with their own transform) into two
  transparent canvas-sized textures from the pool, then the transition shader writes the combined
  premultiplied result over the canvas.
- **Blurred background:** samples the main-track layer after its effect stack, so a filter on the
  main clip carries into the background.
- Textures come from a per-size pool; nothing new is cached across frames (the last-canvas cache
  of render-graph §6 covers paused edits).

### 5.3 WGSL contract

The package's `shader.wgsl` contains functions only; the engine builds one module per pass from
`prelude (generated) + package source + wrapper (generated)`:

```wgsl
// ---- prelude (generated by the engine; the package never declares bindings) ----
struct FxFrame {
  size: vec2<f32>,      // this pass's output size in pixels
  texel: vec2<f32>,     // 1 / size
  time: f32,            // seconds since the clip start (transitions: since the window start)
  progress: f32,        // 0..1, see EffectPass
  mix: f32,             // applied by the wrapper; read-only for the package
  frame: u32,           // project frames since the clip start
  seed: u32,            // stable per instance
};
@group(0) @binding(0) var<uniform> fx: FxFrame;
@group(0) @binding(1) var fx_linear: sampler;          // linear, clamp to edge
@group(1) @binding(0) var src: texture_2d<f32>;        // original input of the effect
@group(1) @binding(1) var prev: texture_2d<f32>;       // output of the previous pass (= src first)
@group(1) @binding(2) var src_b: texture_2d<f32>;      // transitions: side B (src is side A)
// @group(1) @binding(3) reserved: texture_3d<f32> for LUT parameters (0540)
struct Params { /* generated from effect.json in declared order, WGSL uniform alignment */ };
@group(2) @binding(0) var<uniform> params: Params;
fn fx_sample(t: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32>;   // premultiplied
fn fx_luma(c: vec3<f32>) -> f32;                                 // Rec.709 weights on R'G'B'
fn fx_unpremultiply(c: vec4<f32>) -> vec4<f32>;
fn fx_premultiply(c: vec4<f32>) -> vec4<f32>;
fn fx_hash(p: vec2<f32>, seed: u32) -> f32;                      // deterministic noise 0..1
fn fx_height_px() -> f32;                                        // input height in pixels

// ---- package source: shader.wgsl ----
fn fx_main(uv: vec2<f32>) -> vec4<f32> { ... }   // required; extra pass entries as named in passes

// ---- wrapper (generated): vertex stage + fragment that calls the pass entry; for the last pass
// of a package with "mix": true, returns mix(fx_sample(src, uv), out, fx.mix) ----
```

Rules for package authors:

- Inputs and the return value are **premultiplied** R'G'B'A in the working space (render-graph
  §5.1, display-referred Rec.709); colour math that needs straight colour un-premultiplies first.
- `uv` is `0..1` over the output; the input texel at `uv` is the same picture position (outside
  `0..1` only with `pad`). Distances in parameters are fractions of the input height; convert with
  `fx_height_px()` or `fx.texel`. This keeps preview quality and export resolution from changing
  the look.
- No other bindings, no storage textures, no compute, no `textureLoad` outside the input sizes, no
  loops with more than 64 iterations unrolled per pixel per pass (blur uses passes at half scale).
- Determinism: `fx.time`, `fx.frame`, `fx.progress` and `fx_hash` with `fx.seed` are the only
  sources of variation.
- `Params` layout: `f32`/`i32`/`u32` scalars take 4 bytes, `vec2<f32>` aligns to 8, `vec4<f32>`
  to 16; the generator inserts padding fields `_padN` and the CPU side writes the same layout
  (`EffectPass.params`). Maximum 256 bytes.

Compilation: on first use the engine creates the shader module and pipeline per
`(id, version, pass)` on the render (or export) thread and caches it; a compile error marks the
effect broken for the session (bypass, one warning). The test suite guarantees bundled shaders
compile (§10).

### 5.4 Decode and cache

Handles read media beyond the clip's range: readers must accept sample times up to
`a` (resp. `b`) outside the used range. The reader rules of render-graph §5.3 already decode by
time; `playback.md` §7's prefetch adds the right clip's reader before the window starts (the
left clip's reader keeps running into its handle). During a transition two readers of one track
are active, which counts against the reader limit like an overlay clip.

### 5.5 Text rendering

*(Decided 2026-11-29 by ADR-0009 and `docs/design/text.md` §5: cosmic-text layout, CPU raster with
swash + tiny-skia, no glyphon; `build_plan` gains a `&mut dyn TextMeasure` argument.)*

0510's ADR chooses the shaping and rasterisation crates (render-graph §4.4 named `glyphon`; the
ADR confirms or replaces it, permissive licences only, `deny.toml` applies). The rasteriser runs
on the render or export thread with the fonts loaded once; bundled fonts ship as resources like
`effects/` (OFL is fine). Preview and export use the same code, so burn-in of captions (F3.06) is
simply rendering the caption track.

### 5.6 Mixer (volume keyframes)

`Gain` in `engine/src/audio/mix.rs` (feeder and export threads, never the real-time callback)
already evaluates `volume.at(local) x fades` at piece ends and ramps linearly. 0520 adds the
keyframe times inside the block as extra cut points and, inside an eased (non-linear) segment,
cuts every 64 frames (1.3 ms at 48 kHz) so the ramp follows the curve within 0.1 dB. The cut points
are produced by an iterator over the sorted keyframes: no allocation in `mix_block`, as today.
Playback and export call the same function, so audio parity holds.

### 5.7 Export parity

Export renders through `OfflineRenderer` → `Compositor::render` with the same plan
(`FetchPolicy::Exact`), and mixes with `mix_block`. Effects, transitions, adjustment segments, text
and captions therefore need no export-specific code; golden tests render through the offline path.

## 6. IPC changes

All commands follow ADR-0003: thin handlers, `Result<_, IpcError>`, keys not text, `Time` checked
against ±2^53. No new events: everything arrives through `project-changed`.

```rust
// Catalog (0530: command, route and UI, with two sample packages)
#[tauri::command] #[specta::specta]
pub fn list_effects(state: State<AppState>) -> Vec<EffectInfo>;   // immutable per session

pub struct EffectInfo {
    pub id: EffectId, pub version: u32, pub kind: EffectKind,
    pub category: String,                      // key, §9.1
    pub name: LocalizedText, pub description: Option<LocalizedText>,
    pub tags: BTreeMap<String, Vec<String>>,
    pub params: Vec<ParamInfo>,
    pub preview: Option<EffectPreview>,        // { frames: u32, version: String }
    pub default_duration: Option<Time>,        // transitions and animations
    pub slots: Vec<AnimationSlot>,             // animations
}
pub struct ParamInfo {
    pub id: String, pub name: LocalizedText, pub spec: ParamSpecView, // tagged by "type"
    pub default: ParamValue, pub animatable: bool, pub ui: Option<ParamUi>, pub unit: Option<ParamUnit>,
}

// Effects on clips and segments
pub fn add_effect(clips: Vec<ClipId>, effect: EffectId, preset: Option<BTreeMap<String, ParamValue>>,
                  index: Option<u32>) -> Result<(), IpcError>;
pub fn remove_effects(refs: Vec<EffectInstanceRef>) -> Result<(), IpcError>;
pub fn move_effect(clip: ClipId, effect: EffectInstanceId, index: u32) -> Result<(), IpcError>;
pub fn set_effect_enabled(refs: Vec<EffectInstanceRef>, enabled: bool) -> Result<(), IpcError>;
pub fn set_effect_param(refs: Vec<EffectInstanceRef>, param: String, value: ParamValue, at: Time,
                        phase: EditPhase) -> Result<(), IpcError>;
pub fn reset_effect(refs: Vec<EffectInstanceRef>) -> Result<(), IpcError>;
pub fn add_adjustment_clip(track: Option<TrackId>, start: Time, duration: Option<Time>,
                           effect: EffectId, preset: Option<BTreeMap<String, ParamValue>>)
                           -> Result<ClipId, IpcError>;

// Transitions (0550)
pub fn set_transition(clips: Vec<ClipId>, effect: Option<EffectId>, duration: Option<Time>, params: Option<ParamMap>)
                      -> Result<(), IpcError>;
pub fn set_transition_duration(clip: ClipId, duration: Time, phase: EditPhase) -> Result<(), IpcError>;
pub fn set_transition_param(clips: Vec<ClipId>, param: String, value: ParamValue, phase: EditPhase)
                            -> Result<(), IpcError>;

// Animations (0580)
pub fn set_clip_animation(clips: Vec<ClipId>, slot: AnimationSlot, effect: Option<EffectId>,
                          duration: Option<Time>) -> Result<(), IpcError>;
pub fn set_clip_animation_duration(clips: Vec<ClipId>, slot: AnimationSlot, duration: Time,
                                   phase: EditPhase) -> Result<(), IpcError>;

// Keyframes (0520)
pub fn toggle_keyframe(targets: Vec<AnimRef>, at: Time) -> Result<(), IpcError>;
pub fn move_keyframes(keys: Vec<KeyframeRef>, offset: Time, phase: EditPhase) -> Result<(), IpcError>;
pub fn set_keyframe_easing(keys: Vec<KeyframeRef>, easing: Easing) -> Result<(), IpcError>;
pub fn remove_keyframes(keys: Vec<KeyframeRef>) -> Result<(), IpcError>;
pub fn clear_animation(targets: Vec<AnimRef>, at: Time) -> Result<(), IpcError>;
pub fn set_clip_property(clips: Vec<ClipId>, value: PropertyValue, at: Time, phase: EditPhase)
                         -> Result<(), IpcError>;                    // gains `at`

/// Values of a clip's animated properties at `at`, for the inspector while the playhead moves
/// (the UI never interpolates). Cheap and synchronous; the UI calls it at most once per animation
/// frame while paused or scrubbing, and once per 100 ms while playing.
pub fn evaluate_clip(clip: ClipId, at: Time) -> Result<ClipValues, IpcError>;
pub struct ClipValues {
    pub visual: Option<VisualValues>,          // position, scale, rotation, opacity, crop
    pub volume: Option<f32>,
    pub effects: Vec<EffectValues>,            // { effect: EffectInstanceId, mix, params: map }
}
```

Errors: `invalidEdit` for an unknown effect id, a wrong kind for the target (a transition dropped on
a clip, an effect on an audio clip), a value outside the manifest range or of the wrong type, a
non-animatable target, an `at` outside the clip; `trackLocked`; `overlap` for
`add_adjustment_clip` on an occupied span of a given track.

**View changes** (`ipc/types.rs`): `ClipView` gains `effects: Vec<EffectInstanceView>` (the
instance plus `missing: bool`), `transition: Option<TransitionView>` (plus `missing`),
`animations`, and `handles: Option<Handles { before: Time, after: Time }>` for video clips. The
view carries keyframes as the model does (they are already in `visual` and `audio`).
`TrackKind` gains `adjustment` and `caption`.

**`media://` route** (0530): `/effect/<id>/preview?v=<version>` serves the package's
`preview.png` from the catalog (`image/png`, immutable; `404` for an unknown id, a stale `v` or a
package without a preview). The route takes the id, never a path (ADR-0003 §9).

### 6.1 Flow: dropping a filter on a clip

```mermaid
sequenceDiagram
  participant UI as UI library panel
  participant IPC as add_effect handler
  participant Doc as Document
  participant Rnd as preview-render thread
  UI->>IPC: add_effect(clips, warm-film, null, null)
  IPC->>IPC: look up the manifest in the catalog, check kind and targets
  IPC->>Doc: execute AddEffect
  Doc-->>IPC: one history entry addEffect
  IPC-->>UI: project-changed with ClipView.effects
  IPC->>Rnd: SnapshotChanged
  Rnd->>Rnd: build_plan with the catalog evaluates params and mix at t_n
  Rnd->>Rnd: compile the pipeline on first use, run convert, effect passes, layer pass
  Rnd->>Rnd: present
```

### 6.2 Flow: dragging an animated slider

```mermaid
sequenceDiagram
  participant UI as Inspector slider
  participant IPC as set_effect_param handler
  participant Doc as Document
  UI->>IPC: set_effect_param(refs, mix, 0.4, playhead, update)
  IPC->>Doc: gesture_update writes the keyframe at the snapped playhead on a clone of the base
  Doc-->>UI: project-changed
  UI->>IPC: set_effect_param(refs, mix, 0.6, playhead, commit)
  IPC->>Doc: gesture_commit records one entry setEffectParam
  Doc-->>UI: project-changed
  UI->>IPC: evaluate_clip(clip, playhead)
  IPC-->>UI: ClipValues for the inspector fields
```

## 7. UI impact

- `ui/src/features/library/` (new, 0530): tabs, categories, search over `name` and `tags` in the
  current locale with `en` fallback, favourites (preferences key `favoriteEffects: string[]`,
  0150's store), tiles with `media://effect/...` sprite (`background-position` steps, 8 frames,
  animated on hover only), drag sources with a typed payload `{ kind, effectId }`.
- `ui/src/features/inspector/`: Filter, Adjust, Effects, Animation and Transition sections built
  from `ParamInfo` (slider, angle dial, colour, point as two numbers, toggle, select); keyframe
  diamond per animatable field; values shown from `evaluate_clip` when animated.
- `ui/src/features/timeline/`: adjustment and caption track kinds (own colours), transition
  blocks on cuts with edge drag and hatched no-handle bands, keyframe diamonds on clips with drag
  and context menu, drop targets for library items.
- `ui/src/features/preview/`: nothing is drawn over the preview by the DOM. Point parameters and
  the motion path (F2.61) are drawn by the engine's overlay pass (`preview-manipulation.md`) when
  0520/0570 add them; text inline editing uses the docked field (§4.7).
- `ui/src/features/captions/` (0710): caption editor list, presets, transcription dialog.
- i18n: category keys, history label keys, param unit suffixes. Package names come from the
  catalog (ADR-0008 §7).

## 8. Project file

No change in this task. Each implementing task bumps `CURRENT_SCHEMA_VERSION` once with a
migration step and a fixture (ADR-0008 §8):

| Task | Adds | Migration step |
|---|---|---|
| 0510 | `ClipSource::Text.style` | writes the default `TextStyle` into every text source |
| 0520 | `Easing::Bezier` | none (no existing data uses it); bump only |
| 0540 or 0570 (first to land) | `Clip.effects`, `TrackKind::Adjustment`, `ClipSource::Adjustment` | none; bump only |
| 0550 | `Clip.transition` | none; bump only |
| 0580 | `Clip.animations` | none; bump only |
| 0600 | `ClipSource::Shape`, `MediaInfo::animated`, `ClipSource::Media::loop_len` | `stickers_shapes_step`: marks GIF/APNG assets `animated` and gives their clips `loopLen` (`stickers-shapes.md` §7) |
| 0710 | `TrackKind::Caption`, `Text.words`, `TextStyle.highlight` | `caption_step`: inserts `words: []` and the frozen default `highlight` (captions.md §7) |

Effect parameter migrations are not schema migrations: they run from the catalog at load
(§3.3, ADR-0008 §5). Fixtures: each task adds `project-vN.json` with the new data, and 0540 adds
one with an instance at an old effect version and a test that it migrates.

## 9. Library data

### 9.1 Category keys

| Kind | Keys |
|---|---|
| `filter` | `natural`, `warm`, `cool`, `vintage`, `film`, `blackWhite`, `vivid`, `other` |
| `adjust` | `adjust` (one package) |
| `effect` | `basic`, `blur`, `distort`, `glitch`, `retro`, `light`, `frame`, `other` |
| `transition` | `basic`, `slide`, `zoom`, `blur`, `glitch`, `light`, `shape`, `other` |
| `animation` | `fade`, `zoom`, `slide`, `spin`, `bounce`, `other` (slot comes from `slots`) |

Adding a key is a UI i18n change and a schema change of the manifest parser; packages in an
existing key need no UI change.

### 9.2 Preview strips

`preview.png` is 8 frames of 160 x 90 side by side (1280 x 90, RGB, PNG), rendered on WARP by an
ignored generator test (`cargo test -p engine --test effect_previews -- --ignored`) through
`OfflineRenderer`: filters and effects on a committed sample image (self-made or CC0, licence noted
next to it) at default parameters, progress 0 to 1 over the frames for transitions (two sample
images) and animations. The strips are committed. A package without a strip shows its name only.

### 9.3 User presets (F2.35, later F2.17)

A user preset is `{ name (user text), effect: EffectRef, params }` in the app-data file
`presets.json` (0540 adds it next to preferences, same atomic write). Applying one is
`add_effect(clips, id, Some(params))`; the preset is migrated like an instance when its version is
old.

## 10. Performance budget

Reference machine as in render-graph §13, measured on the Iris Xe with the GPU timestamp timing
tests (`render::timing`, extended) and `build_plan` timing.

| What | Budget |
|---|---|
| `build_plan` for the ADR-0003 benchmark project with 3 effects and 4 keyframed properties per clip | ≤ 0.5 ms |
| `Animated::at` with 100 keyframes | ≤ 1 µs |
| 1080p canvas at 1280 x 720 preview, 4 layers, a filter on each + one adjustment segment | composite ≤ 6 ms GPU |
| Same during a cross dissolve on the main track | composite ≤ 8 ms GPU; playback at 30 fps without dropped frames (playback.md §11 counters) |
| First use of an effect (shader module + pipeline) | ≤ 30 ms, once per session |
| Text clip re-raster after a style change, 1080p, 3 lines | ≤ 4 ms CPU + upload |
| Mixer with keyframed volume on 8 voices | no change in feeder headroom (playback.md §11) |
| Export 1080p30 with the scene above | ≥ 2x real time on the iGPU (export.md budget unchanged) |

## 11. Test plan

**`app-core` (unit + proptest):**

- Manifest parsing: every bundled `effects/*/effect.json` parses; ids equal folder names; every
  `version > 1` has its steps; defaults in range; unknown category rejected. Hand-written invalid
  manifests produce the right `PackageError`.
- Catalog: `check` and `migrate` (rename, remove, setIfAbsent; newer version stays `missing`;
  unknown id stays `missing` and round-trips unchanged through save/load).
- `Animated::at`: identity at keyframes, hold, linear midpoint, named curves against reference
  values, Bézier monotonic in x, proptest that results are finite and between the neighbouring
  values for non-overshooting curves.
- Retime: trim and split insert boundary keyframes so `at` is unchanged inside the clip
  (proptest); speed change keeps keyframes on content.
- Commands: each command in §4.4 applies, reverts exactly, records one entry, respects locked
  tracks; `normalize_transitions` after move, delete, trim, split; transition clamps; animation
  scaling for short clips (in + out never overlap, task 0580 done-when).
- Validation: the new invariants of §4.2, each with a failing case.
- Captions: word partition on split and merge, word re-timing on text edit, UTF-8 boundaries.

**`engine`:**

- Every bundled shader compiles on WARP (a test iterates the catalog) and the generated `Params`
  layout matches the CPU writer (a round-trip test that reads back a debug pass).
- Golden frames: one per package at default parameters (`golden/effects/<id>.png`, generated
  for new packages with `CUTFRAME_UPDATE_GOLDEN=1`); plus scenes for stack order, disabled
  effect, `mix` 0.5, adjustment segment affecting only the tracks below it (0540 done-when),
  transition at progress 0.25 / 0.5 / 0.75 with and without handles (held frame, 0550 done-when),
  animation in and out on a short clip, keyframed position and opacity at three frames.
- Preview/export parity: the same scenes through the preview compositor path and
  `OfflineRenderer` give identical pixels (0520 done-when for position + opacity).
- Mixer: keyframed volume, linear and eased, compared with a per-sample reference within 0.1 dB.
- `build_plan` insta snapshots with effects, an adjustment item and a transition item.

**`ui` (Vitest):** library filtering, search and favourites; parameter widget selection from
`ParamInfo`; keyframe diamond state from the view; transition edge drag sends absolute durations;
caption preset application sends one call.

**devops:** `bundle.resources` maps `../effects/` to `effects/` (and `fonts/` for 0510); the
installer smoke test checks that `effects/adjust/effect.json` exists in the installed tree.
`deny.toml` accepts the text crates chosen in 0510.

## 12. Task breakdown

Ordered so that text (0510) and captions (0710) can start right after this design.

**0510 (text, next):** architect ADR for the text stack; backend `TextStyle`, schema bump,
`LayerContent::Text`, raster cache, `add_text_clip` / `set_text` / `set_text_style`; text clips
get effects and animations automatically once those land. The plan already skips nothing else.
Frontend: add text, styling panel, docked inline editor.

**0710 (captions, after 0510):** architect ADR for speech-to-text (model, download, cost); backend
`TrackKind::Caption`, `words`, `highlight` and the renderer's fill override, transcription on the
existing `JobManager` (§12.1), SRT/ASS/LRC import and SRT/TXT export in `app-core`, `AddCaptions`
as one command; frontend caption editor, presets, karaoke toggle.

**0520 (keyframes):** `Animated::at` interpolation, `Easing::Bezier`, `Interpolate`, retime
changes, keyframe commands, `set_clip_property` with `at`, `evaluate_clip`, mixer cut points;
frontend diamonds, navigation, timeline markers, easing menu and graph editor, motion path overlay.

**0530 (library):** backend `app_core::effects` (manifest, catalog), resource loading,
`list_effects`, the `media://effect` route, the preview generator; devops resource mapping;
frontend library panel. Ships with two sample packages (one filter, one effect) to prove the path.

**0540 / 0570 (filters, adjustments, effects):** model `effects`, `TrackKind::Adjustment`,
adjustment clips, effect commands, `EffectPass` in the plan, effect passes and adjustment items in
the compositor, WGSL prelude and wrapper; packages; inspector sections.

**0550 (transitions):** `Clip.transition`, handles, `normalize_transitions`, transition items in
plan and compositor, reader prefetch for the right clip, commands, timeline UI.

**0580 (animations):** `ClipAnimations`, motion-curve evaluation and composition in the plan,
animation packages, inspector tab.

### 12.1 Jobs for transcription (0710, without 0700)

0710 does not need task 0700's queue work. It uses what exists (`src-tauri/src/jobs.rs`,
`05-ipc-contract.md` §8): `JobManager::start_dedicated` (its own named thread, below-normal
priority), the cancel flag, `job-progress` / `job-finished`, and `JobHost::edit` to apply one
`AddCaptions` command when it finishes. It adds only: new `JobStage` keys (`downloadingModel`,
`extractingAudio`, `transcribing`), a single-slot guard like `ExportSlot` (one transcription at a
time, `busy` otherwise), and progress from the recogniser's callback. Priorities, per-kind limits
and a visible job list stay in 0700.

## Risks

- **Shader authoring mistakes** (wrong premultiplication, resolution-dependent constants) show only
  visually. The golden frame per package and a half-quality preview check in review catch most.
- **Runtime compilation differences between drivers.** All golden tests run on WARP; the D3D12
  compiler of real drivers may reject something WARP accepts. Shaders stay simple (no extensions),
  and a compile failure bypasses the effect instead of failing the frame.
- **Transition handles cost a second reader** on the main track; on the iGPU with two 4K HEVC
  sides this is the heaviest frame. The budget in §10 is measured with that case.
- **Untagged `ParamValue`** depends on variant order; the manifest check after deserialization is
  what makes a value valid, and a test covers every type's round trip.
- **Keyframe UX in an easy editor**: "a change at the playhead writes a keyframe" once a property is
  animated is the familiar behaviour of consumer editors, but it surprises users who forget a
  property is animated; the filled/hollow diamond and the inspector's animated tint must be clear.

## As built (task 0520 backend, 2026-11-30)

Keyframes and easing are implemented as §4.3, §4.4, §5.6 and §6 describe, for the clip properties
(`position`, `scale`, `rotation`, `opacity`, `crop`, `volume`) of every clip with `visual` or
`audio`, text and caption clips included. How it works today: `docs/architecture/02-domain-model.md`
§6, `03-edit-model.md` §3 and §7, `05-ipc-contract.md`, `07-preview-and-render.md`,
`09-audio-and-playback.md`. Differences from the text above:

- **Where the code lives.** Evaluation, easing, `Interpolate` and the edits on `Animated` are in
  `crates/app-core/src/animation.rs` (not `props.rs`); the commands in `command/keyframes.rs`.
  `Easing` lost `Eq`/`Hash` (the Bézier carries `f32`).
- **Generic mechanism.** `Clip::visit_animated(&mut impl AnimatedVisitor)` runs on every animated
  property (retime, speed scaling, freeze) and `Clip::animated_mut(PropertyKey)` returns an
  `AnimatedMut` (`Scalar` / `Point` / `Insets`) for the commands. 0540/0570 add their `mix` and
  parameters to the visitor, an `AnimatedMut` variant for `ParamValue` (with its `Interpolate`
  impl) and `AnimTarget::Effect`; 0560 adds masks the same way. No other keyframe code changes.
- **`AnimTarget` has only `Clip { property }`** for now; `Effect { effect, param }` lands with
  `Clip.effects`. `ClipValues` (`evaluate_clip`) has `visual` and `volume`, no `effects` yet.
- **`set_clip_property` takes `at: Option<Time>`**, not `Time`: `null` sets the static value (the
  old behaviour, which an animated property does not show); the UI passes the playhead. An `at`
  outside a clip whose property is keyframed fails (`KeyframeOutOfRange` → `invalidEdit`); static
  clips in the same selection ignore it.
- **Boundary keyframes keep the curve exactly.** A trim or split that drops keyframes inserts the
  boundary keyframe with `Animated::cut_at`: the segment's curve is split by de Casteljau
  subdivision of its cubic Bézier and each half renormalised, so the animation inside the clip is
  unchanged (proptest `window_keeps_the_values_inside`). A split named curve becomes a custom
  `bezier` on the halves. A half whose value does not change becomes `linear`. A piece of a
  custom curve can need control points out of range (x outside 0..=1 where the curve's x speed
  changes sharply, y beyond -1..=2 where its value barely changes); those are clamped and only
  then is the piece approximate. The values at the cut stay exact in every case (proptest
  `window_keeps_the_edge_values_exactly`). `linear` and `hold` split into themselves.
- **Toggle does not split curves.** A keyframe added between two keyframes (`toggle_keyframe`,
  `set_clip_property` with `at`) takes the evaluated value and the easing of the segment it lands
  in; the earlier keyframe keeps its easing. Inside an eased segment the motion therefore changes
  slightly (it is a user edit), but the easing menu keeps showing the named curves.
- **`move_keyframes`** rounds the offset to whole project frames (halves away from zero) and clamps
  it per clip so the clip's moved keyframes stay inside `0..=duration`.
- **`remove_keyframes`** emptying a property makes the **earliest** removed keyframe's value the
  static value. **`clear_animation`** clamps `at` into the clip.
- **Speed change:** keyframe offsets are scaled by `new_duration / old_duration`, rounded to the
  nearest flick; keyframes that collide after rounding keep the first.
- **Not in the design:** a freeze frame holds every animated property at its value at the freeze
  point (no keyframes on the still); pasted attributes (F2.96) are windowed to the target like a
  trim (boundary keyframe at the target's end) instead of dropping keyframes past it. Reversing a
  clip leaves its keyframes where they are on the timeline.
- **Mixer cut points:** pieces end at every volume keyframe's first sample and at the fade knees,
  and every 64 frames inside any animated non-hold segment, linear included (a linear volume under
  a linear fade is quadratic). A `hold` segment keeps its value up to the next keyframe's sample
  instead of ramping into it.
- **Consumers clamp** through `VisualProps::values_at` (`VisualValues`) and
  `AudioProps::volume_at`; `evaluate_clip` returns those clamped values at the frame that
  contains `at` (the render plan's quantisation), so the inspector shows what is drawn.
- **Motion path (F2.61)** is drawn by the engine overlay (`render/overlay.rs`) for the clip with
  handles when its position has two or more keyframes: a polyline through the keyframe centres
  with a dot per keyframe. Both axes share a keyframe's easing, so each segment is a straight line;
  the small run past the ends of an overshooting curve is not drawn. The path is not sent over
  IPC (`PreviewLayout` in the bindings is unchanged).
- **Schema:** v7 → v8 (`keyframe_step`, version bump only), fixture `project-v8.json`.

## Task 0540 decisions (2026-12-07)

Addendum for F2.28-F2.37. Everything in §3-§9 still holds; this section only decides what was
open. 0570 has not landed, so 0540 builds the whole clip-effect path (§4.2 model, §4.4 commands
marked 0540/0570 plus `SetEffectEnabled`, §5.1-§5.3 plan, passes, prelude and wrapper,
`AnimTarget::Effect`, `ClipValues.effects`). `MoveEffect` and the Effects tab stay in 0570.

### A. Packages

**`adjust`** (kind `adjust`, category `adjust`, `"mix": false`, new manifest flag `"lut": true`).
One instance per clip holds F2.29-F2.31 and the LUT (§B). All params are `float`, `ui: slider`,
`unit: percent` (UI shows x100), animatable, and **neutral at the default**, so a default
instance renders the input unchanged.

| Group (UI) | Param ids | Range | Meaning at the extreme (shader, display-referred unless noted) |
|---|---|---|---|
| Light (F2.29) | `exposure` | -1..1 | ±2 stops, applied in linear light |
| | `brightness` | -1..1 | mid-tone lift/drop (gamma-like, ends stay fixed) |
| | `contrast` | -1..1 | S-curve around 0.5; -1 flat, +1 strong |
| Colour (F2.29) | `temperature`, `tint` | -1..1 | linear gains: `r *= 1 + 0.3t`, `b *= 1 - 0.3t`; `g *= 1 - 0.3k` (+ = magenta) |
| | `saturation` | -1..1 | -1 grey, +1 double |
| Tone (F2.30) | `highlights`, `shadows` | -1..1 | luma-masked curves on the upper / lower half |
| | `whites`, `blacks` | -1..1 | levels: white point `1 - 0.2*whites`, black point `-0.2*blacks` |
| | `vibrance` | -1..1 | saturation weighted towards low-saturation pixels |
| | `fade` | 0..1 | lifts blacks, lowers contrast (matte) |
| Detail (F2.31) | `sharpen` | 0..1 | unsharp mask, 5 taps from `src`, radius 0.001 of the input height |
| | `clarity` | -1..1 | mid-tone local contrast against the blurred `prev` |
| | `vignette` | 0..1 | darkens the edges, aspect-aware, radius in input heights |
| | `grain` | 0..1 | luma noise from `fx_hash(cell, fx.seed + fx.frame)`, cell = 1/1080 of the input height |
| LUT (F2.36) | `lutAmount` | 0..1, default 1 | blend of the LUT result; no LUT = identity |

Order in `fx_main`: LUT, white balance, exposure, whites/blacks, highlights/shadows, contrast,
brightness, saturation/vibrance, clarity/sharpen, fade, vignette, grain. Passes:
`clarity_h` (scale 0.25), `clarity_v` (scale 0.25), `fx_main` (separable Gaussian of radius 0.02
input heights, at most 25 taps per pass; well inside the 64-tap rule). The constants above are the
contract for auto adjust (§C); the backend may tune the others, and the golden frames freeze them.
`app_core::adjust` holds the CPU formulas for white balance, exposure and levels (used by auto
adjust and as the oracle of a GPU-vs-CPU test).

Prelude additions (generated, available to every package): `@group(1) @binding(3) var fx_lut_tex:
texture_3d<f32>` (always bound; a 2x2x2 identity texture when the instance has no LUT, which is an
exact identity under trilinear filtering), `fn fx_lut(rgb) -> vec3<f32>` (trilinear in `f32` with
`textureLoad` since task 0750, ADR-0014: the sampler has 8-bit weights), `fx_to_linear`, `fx_to_display` (sRGB-like 2.2 transfer, matching
render-graph §5.1), `fx_saturation(rgb, s)`. The manifest parser accepts `"lut": true` on `adjust`
only.

**Filters** (kind `filter`, `params: []`, intensity = instance `mix`, new instances start at
`mix` 1). `warm-film` stays as is (v1, its own params). New, version 1:

| Id | Category | Look |
|---|---|---|
| `clean-bright` | natural | slight lift, a touch of contrast and vibrance |
| `portrait-soft` | natural | low contrast, warm mid-tones, soft highlights |
| `golden-hour` | warm | orange highlights, warm white balance |
| `cool-breeze` | cool | blue cast, crisp contrast |
| `teal-orange` | film | teal shadows, orange skin/highlights (cinematic) |
| `faded-matte` | vintage | lifted blacks, low saturation |
| `retro-70s` | vintage | yellow-brown cast, faded, soft contrast |
| `mono-classic` | blackWhite | neutral black and white, gentle contrast |
| `mono-noir` | blackWhite | hard black and white, crushed blacks |
| `vivid-pop` | vivid | stronger saturation and contrast |
| `moody` | other | darker, desaturated greens, cool shadows |

Each is a single-pass per-pixel grade (no neighbourhood taps), with a `preview.png` from the
generator.

### B. LUT import (F2.36)

- **Reference:** a project-level table, like media (ADR-0002 §7 applies unchanged, so no new
  ADR): `Project.luts: Vec<LutItem>`, `LutItem { id: LutId, name: String, path: MediaPath }`
  (name = file stem; `relative` written on save by the same helpers as media). The `adjust`
  instance names it with a new field `EffectInstance.lut: Option<LutId>` (serde default, skipped
  when `None`). Not a parameter: `ParamValue` stays as is. Unused table entries are kept; they are
  the "LUTs in this project" list of the picker. Not copied into app data (not portable) and not
  embedded (a 65³ cube is ~8 MB of JSON per autosave).
- **Parser** (`app_core::lut`, pure, from `&str`): `parse_cube(text) -> Result<CubeLut, LutError>`,
  `CubeLut { size: u32, data: Vec<[f32; 3]> }` (R fastest, then G, then B). Accepts `TITLE`,
  comments, `LUT_3D_SIZE` 2..=65, `DOMAIN_MIN 0 0 0` / `DOMAIN_MAX 1 1 1` only; rejects 1D LUTs
  (`LUT_1D_SIZE`), other domains, `LUT_3D_INPUT_RANGE` other than `0 1`, wrong row count and
  non-finite values. Rare in creative LUTs; YAGNI.
- **Data path:** `src-tauri/src/luts.rs` keeps a `LutStore` (`Arc<RwLock<HashMap<LutId,
  Arc<CubeLut>>>>`), filled when a project opens (in the open path next to the media status check;
  relative path first, then absolute), on import and on relink. The preview compositor and every
  `OfflineRenderer` get the store handle like the fonts (`set_luts`). `EffectPass` gains
  `lut: Option<LutId>`; the compositor uploads an `Rgba16Float` 3D texture on first use and caches
  it per `(LutId, Arc pointer)`, so a relink re-uploads.
- **Missing or unreadable file:** the LUT is skipped (identity), the rest of `adjust` still
  renders, `LutView.missing` is true; the inspector shows a badge with "Locate…", the export
  dialog's missing-files notice counts missing LUTs. Never a load error.
- **Schema:** 9 → 10 bumps once for `Clip.effects`, `TrackKind::Adjustment`,
  `ClipSource::Adjustment`, `EffectInstance.lut` and `Project.luts` (step `effects_step`: bump
  only), fixture `project-v10.json` with a filter, an adjust instance with a keyframed param and a
  LUT, an adjustment track, and a filter instance at an old package version for the catalog
  migration test (§8). Validation: LUT ids unique, every `EffectInstance.lut` names a table entry.

### C. Auto adjust (F2.32)

> **Extended by task 0950:** `auto-enhance-cover.md` §2 replaces the frame and the analysis below (several frames of
> the clip, faces, three more parameters). The command, the errors and the undo step are unchanged.

- Media and freeze clips only (the UI disables it for colour, text and adjustment clips).
- **Frame:** the preview thread renders the clip alone at the playhead (clamped into the clip),
  its own effects bypassed, fitted, no transform, at 256 px wide, and returns RGBA8
  (`PreviewHandle::sample_clip(clip, at) -> Option<OffscreenFrame>`, the same mechanism as
  `render_frame`, 5 s timeout). One frame is enough for a hobby editor; HDR is already tone mapped.
- **Analysis** (`app_core::adjust::auto(rgba, w, h) -> BTreeMap<String, f32>`, pure): white
  balance by grey world over pixels with luma 0.15..0.85 (linear), solved for `temperature` and
  `tint` with the gains of §A, each clamped to ±0.6; then `exposure` that puts the median luma at
  0.42, clamped to ±0.5 (±1 stop); then `blacks` / `whites` that map the 0.5 % / 99.5 % luma
  percentiles of the corrected pixels to 0 / 1, clamped to -0.6..0 / 0..0.6. It sets exactly these
  five params; the user's other adjust values stay.
- **IPC:** `async fn auto_adjust(clips: Vec<ClipId>, at: Time) -> Result<(), IpcError>`: analyses
  each media clip's frame, then runs one `Batch` (ADR-0006) labelled `autoAdjust`: `AddEffect` of
  `adjust` where a clip has none, then `SetEffectParam` per value with `at` (keyframed params get a
  keyframe there). Errors: `invalidEdit` when no listed clip is a media clip; `io` when the
  preview thread gives no frame.

```mermaid
sequenceDiagram
  participant UI as Adjust tab
  participant IPC as auto_adjust (async)
  participant Rnd as preview-render thread
  participant Doc as Document (main thread)
  UI->>IPC: auto_adjust([clip], playhead)
  IPC->>Rnd: sample_clip(clip, at) at 256 px, effects bypassed
  Rnd-->>IPC: RGBA8 frame
  IPC->>IPC: app_core::adjust::auto -> 5 values
  IPC->>Doc: Batch autoAdjust: AddEffect adjust if absent + SetEffectParam x5 at playhead
  Doc-->>UI: project-changed (one history entry)
```

### D. Apply to all (F2.33)

`apply_effect_to_all(source: EffectInstanceRef, at: Time) -> Result<(), IpcError>`: the source
must be a `filter` or `adjust` instance on a clip with `visual`. "All" = every other clip on
**video tracks** (main and overlay video tracks, media, freeze and colour clips; hidden tracks
included); text, caption, audio and adjustment tracks and locked tracks are skipped. Each target
gets `AddEffect` with the source's `EffectSettings` evaluated at `at` (clip-local of the source):
static `params`, `mix` and `lut`; keyframes are not copied (they are timed to the source clip).
Existing instances of that kind are replaced (one per clip). One history entry, label
`applyEffectToAll`.

### E. Shared settings type and changed `add_effect`

```rust
/// Static values for a new instance: presets, apply-to-all, auto adjust.
pub struct EffectSettings {
    #[serde(default)] pub params: BTreeMap<String, ParamValue>,
    pub mix: Option<f32>,        // None = 1
    pub lut: Option<LutId>,      // adjust only; must be in Project.luts
}
pub fn add_effect(clips: Vec<ClipId>, effect: EffectId, settings: Option<EffectSettings>,
                  index: Option<u32>) -> Result<(), IpcError>;
pub fn add_adjustment_clip(track: Option<TrackId>, start: Time, duration: Option<Time>,
                           effect: EffectId, settings: Option<EffectSettings>)
                           -> Result<ClipId, IpcError>;
```

`AddEffect.preset` becomes `settings: Option<EffectSettings>` accordingly.

### F. User presets (F2.35)

App-data file `presets.json` (next to preferences, same atomic write, own `version` and load
steps like `preferences.rs`), owned by `src-tauri/src/presets.rs`:

```jsonc
{ "version": 1,
  "presets": [ { "id": "0193…uuid", "name": "My vlog look",
                 "effect": { "id": "adjust", "version": 1 },
                 "params": { "exposure": 0.12, "contrast": 0.2 } } ] }
```

A preset holds an `adjust` instance's static non-default params evaluated at the playhead: no
keyframes, no `mix`, **no LUT** (LUT ids are per project). Name: trimmed, 1..=64 chars; at most
200 presets; an unreadable file starts empty and is kept as `presets.json.bak`. Not part of
undo.

```rust
pub struct UserPreset { pub id: String, pub name: String, pub effect: EffectRef,
                        pub params: BTreeMap<String, ParamValue> }
pub fn list_presets(state: State<AppState>) -> Vec<UserPreset>;
pub fn save_preset(source: EffectInstanceRef, at: Time, name: String)
                   -> Result<Vec<UserPreset>, IpcError>;
pub fn delete_preset(id: String) -> Result<Vec<UserPreset>, IpcError>;
```

Applying a preset is its own command, which builds `EffectSettings` and runs `AddEffect`:
`apply_preset(clips: Vec<ClipId>, id: String) -> Result<(), IpcError>` migrates `params` with the
package's steps (§3.2) and fails with `invalidEdit` for a newer package version. Renaming is out of
scope (delete and save again).

### G. Before/after (F2.37)

- Preview-only state, never in the project, never in export: `set_preview_compare(enabled: bool)`
  (like `set_preview_quality`); the UI resets it to off on project close.
- **Split view with a fixed centre divider:** left half "before", right half "after". The engine
  overlay draws a 1-logical-pixel divider; no draggable handle (the DOM cannot draw over the
  preview, and a drag gesture on the native preview is not worth it). Toolbar toggle button in the
  preview toolbar and the `\` shortcut.
- **Rendering:** the engine builds a second plan with `PlanOptions { bypass_looks: true }`
  (`build_plan_with` gains the options): it drops clip instances of kind `filter`, `adjust` and
  `effect` and every `PlanItem::Adjustment`, and keeps transforms, keyframes, animations and
  transitions. Both plans composite into canvas textures; the present pass samples "before" left
  of the divider. Works paused and during playback (twice the composite cost, compare mode only).
  The offscreen `render_frame` honours it (e2e can check it); `OfflineRenderer` has no compare.

### H. Keyframes (`AnimTarget::Effect`)

In scope: `AnimTarget::Effect { effect, param }` for filter `mix` (intensity) and every `adjust`
param (all float). `mix` on `adjust` is rejected (`"mix": false`). Diamonds on the intensity
slider and on every adjust slider; `evaluate_clip` returns `ClipValues.effects`. Retime, split,
speed and freeze go through `Clip::visit_animated` (as built, 0520).

### I. Other commands and IPC in 0540

```rust
pub fn set_effect_enabled(refs: Vec<EffectInstanceRef>, enabled: bool) -> Result<(), IpcError>;
/// Parses the file (off the main thread), then one Batch `importLut`: adds a LutItem (or reuses
/// the item with the same absolute path), adds `adjust` where a clip has none, sets its `lut`.
pub async fn import_lut(clips: Vec<ClipId>, path: String) -> Result<LutId, IpcError>;
/// Sets (or clears) the LUT of each clip's adjust instance, adding one if absent. `setEffectLut`.
pub fn set_effect_lut(clips: Vec<ClipId>, lut: Option<LutId>) -> Result<(), IpcError>;
/// Parses the new file, then `SetLutPath` (`relinkLut`, undoable) and refreshes the LutStore.
pub async fn relink_lut(id: LutId, path: String) -> Result<(), IpcError>;
pub fn auto_adjust(..), apply_effect_to_all(..), list_presets(..), save_preset(..),
    delete_preset(..), apply_preset(..), set_preview_compare(..);   // above
```

New `IpcError` kind `invalidLut` (any `LutError`; the message names the line); file errors use
`fileNotFound` / `io`. View: `ProjectState.luts: Vec<LutView { id, name, path, missing }>`;
`ClipView.effects` as §6 (instance incl. `lut`, plus `missing`); `TrackKind` gains `adjustment`.
New history label keys: `addEffect`, `removeEffects`, `setEffectEnabled`, `setEffectParam`,
`resetEffect`, `addAdjustmentClip`, `autoAdjust`, `applyEffectToAll`, `importLut`,
`setEffectLut`, `relinkLut` (en + pl).

### J. Parity and UI

- **Parity:** filters, adjust, LUTs and adjustment items are plan data (`EffectPass` with `lut`),
  rendered by the same compositor code for preview and `OfflineRenderer`; the LUT store is shared.
  Compare mode is a preview engine flag outside the plan. Golden scenes render through the offline
  path and one through the preview path (identical pixels).
- **Frontend:** Inspector **Filter** tab (grid of filter tiles by category, "None", intensity
  slider with diamond, Apply to all); **Adjust** tab (groups Light, Colour, Tone, Detail, LUT as
  in §A, collapsible; each slider a gesture with a diamond; buttons Auto, Reset, Save preset,
  Apply to all; preset list with apply and delete; LUT picker of project LUTs + "Import .cube…" +
  missing badge with "Locate…"); library Filters and Adjust tabs (drop on clip, or on empty track
  space to create an adjustment clip); timeline adjustment track kind with its own colour and an
  "Add adjustment layer" action (`add_adjustment_clip` with `adjust` defaults at the playhead);
  adjustment clips show the Filter and Adjust tabs only; preview toolbar compare toggle. Every
  string gets its Polish translation.

### K. Tests

**app-core:** `parse_cube` (valid 2/17/65, comments and TITLE, 1D rejected, non-default domain
rejected, wrong row count, NaN); `adjust::auto` on synthetic frames (dark → exposure > 0, blue cast
→ temperature > 0, green cast → tint > 0, well-exposed neutral → all |v| < 0.05, clamps hold);
commands: `AddEffect` replaces the filter/adjust of the same kind, `SetEffectParam` sparse
default removal and keyframe at `at`, `ResetEffect`, `SetEffectEnabled`, `AddAdjustmentClip`
(new track at the top of the overlays, overlap fails), apply-to-all target set (skips text,
caption, audio, adjustment and locked tracks; one entry), `importLut` batch (dedupe by path, one
entry, undo removes the item), `SetLutPath`; split/paste/duplicate give new instance ids;
validation (adjustment clips only on adjustment tracks without `visual`/`audio`, unique instance
ids, `mix` 0..=1, LUT ids exist); migration v9 → v10 with the fixture; catalog migration of the
old-version instance. Every bundled manifest parses (`lut` only on `adjust`).

**engine (golden frames on WARP, offline path, `golden/effects/`):**

- `adjust-identity`: default `adjust` (no LUT) equals the input within 1/255.
- One per adjust param at a non-neutral value (`+0.5`, or `0.5` for 0..1 params, plus `-0.5` for
  `exposure` and `contrast`): 16 params + `lutAmount` 0.5 with the sample LUT.
- `adjust-cpu-oracle`: white balance, exposure and levels on a gradient match `app_core::adjust`
  within 1/255.
- One per filter package at `mix` 1 (12, warm-film included).
- LUT: identity `.cube` (size 17, generated in the test) equals the input within 1/255; a sample
  committed 9³ LUT (`crates/engine/tests/fixtures/luts/sample-9.cube`, self-made) golden.
- Filter at `mix` 0.5 equals the per-pixel midpoint of `mix` 0 and `mix` 1 within 1/255;
  keyframed `mix` at three frames.
- Disabled instance equals no instance (exact).
- Adjustment clip (mono-classic) between two video tracks: the lower track is affected, the upper
  is not; outside the clip's time range nothing changes.
- Missing LUT renders as no LUT (exact).
- Before/after: `build_plan` insta snapshot with `bypass_looks`; one split-frame golden.
- Preview/export parity for the adjustment scene.

**ui (Vitest):** filter grid applies and shows the selected filter; intensity and adjust sliders
send gesture phases with `at`; adjust groups built from `ParamInfo`; Auto/Reset/Apply-to-all call
the right commands; preset save/delete/apply store; LUT picker states incl. missing; compare
toggle and shortcut. **e2e:** apply a filter, change one adjust slider, add an adjustment layer,
toggle compare (`window.__cutframeE2E` hooks as needed).

### L. Task order

1. backend: model + schema 10 + commands + `AnimTarget::Effect` + `lut` parser + `adjust::auto`
   (app-core); 2. backend: prelude/wrapper, effect passes, adjustment items, LUT textures, compare
   mode, `sample_clip` (engine); 3. backend: packages + previews + goldens; 4. backend: IPC,
   presets.json, LutStore, `pnpm bindings`; 5. frontend: Filter/Adjust tabs, presets, LUT picker,
   adjustment track, compare toggle, i18n; 6. catalog rows F2.28-F2.37 and
   `docs/architecture/` (02, 06, 07) updated.

## As built (task 0540 backend, 2026-12-07)

The model, commands, engine passes, packages, LUTs, compare mode, auto adjust and IPC of the 0540
addendum are implemented. How it works today: `docs/architecture/02-domain-model.md` §3,
`05-ipc-contract.md` §4.1, `06-media-pipeline.md` §10.1 and `07-preview-and-render.md` §9.2.
Differences from the text above:

- **Adjustment items** are `LayerContent::Adjustment` entries in `RenderPlan.layers` (at their
  track's place in the bottom-to-top order, with the canvas as transform), not a separate
  `PlanItem` list. An adjustment clip without an active pass (no effects, all disabled or
  missing) adds no layer.
- **Instance ids of copies** (split, paste, duplicate, freeze) are derived from the new clip id
  and the original instance id (`derive_instance_id`), so redo recreates the same ids.
- **Replacing one instance per kind.** `AddEffect` and `ApplyEffectToAll` replace instances of the
  packages the handler lists (`replacing`: every installed package of the same kind for `filter`
  and `adjust`); app-core does not read the catalog.
- **Keyframes.** `AnimTarget::Effect { effect, param }` with `param` `"mix"` for the intensity;
  `SetEffectParam` with `"mix"` sets it (keyframe at `at` when keyed). `toggle_keyframe` checks
  effect targets against the manifest in the handler and passes each parameter's default
  (`ToggleKeyframe::with_defaults`), so a keyframe on an unstored parameter starts from it.
- **Fixture.** `project-v10.json` has no instance at an old package version: the catalog
  migration is tested in `effects/instance.rs` with a synthetic two-version manifest.
- **Engine limits.** Pass `pad > 0` is not supported (no package uses it); a package whose
  `Params` exceed 256 bytes is bypassed (the bundled ones are far below). Effect results are not
  cached across frames; bind groups are made per composite. Half floats out of range saturate to
  infinity in LUT texels (values come from parsed, finite LUTs).
- **Compare mode.** The divider is a 2-render-pixel white column copied into the canvas (not a
  1-logical-pixel overlay line), so `render_frame` shows it too; the left half of the "before"
  canvas is copied over the "after" canvas with `copy_texture_to_texture` instead of a present
  pass that samples two textures. Turning compare off invalidates the compositor's last canvas.
- **`sample_clip`** is `engine::render::sample_clip(gpu, project, clip, at)`: a synthetic project
  holding only the clip (no effects, animations or transform, `fill` so no letterbox bars bias the
  analysis) rendered by its own `OfflineRenderer` on the preview's device in `spawn_blocking`,
  not a message to the preview thread (the preview never stalls, and the frame is exact). No 5 s
  timeout: it blocks the worker while decoding.
- **`auto_adjust`.** A clip without `adjust` gets `AddEffect` with the analysed values as static
  settings (zeros omitted, sparse) instead of `AddEffect` followed by `SetEffectParam`; a clip
  with one gets `SetEffectParam` per value at `at` (default 0, so a zero removes the stored
  value). Also fails with `unavailable` without a GPU or without the `adjust` package. Media and
  freeze clips on video tracks qualify (`source.media()` and `visual`).
- **`import_lut`** with no clips only adds the LUT to the project (or does nothing when the file
  is already there) and still returns its id. The LUT store is filled before the edit, so the
  `project-changed` after it already reports `missing: false`.
- **Presets.** `presets.json` is read on first use (`PresetStore`); an unreadable, invalid or
  other-version file is copied to `presets.json.bak` and the list starts empty. `apply_preset`
  drops values that no longer fit the package after migration instead of failing; a preset of a
  newer version fails with `invalidEdit`.
- **Export notice for missing LUTs.** No new `ExportIssue`: a missing LUT never blocks an export,
  and the UI already has `project.luts[].missing` and each clip's `effects[].lut` to count them.
- **Adjust constants** beyond §A's contract (frozen by the goldens): highlights/shadows add
  `±0.25` masked by `smoothstep` on the upper/lower luma half; contrast mixes towards
  `smoothstep` (+) or grey 0.5 (-); brightness is `pow(c, 2^-b)`; vibrance scales saturation by
  `1 + v (1 - chroma)`; clarity adds `1.5 · clarity · (luma - blurred luma) · midtone mask`;
  sharpen adds `2 · sharpen` times the difference to the 4-neighbour mean; fade mixes towards
  `0.78 c + 0.12`; vignette darkens by `0.8 · v · smoothstep(0.35, 1.0, d)` with `d` in input
  heights; grain adds `0.2 · g · (hash - 0.5)`.
- **Goldens** live in `crates/engine/tests/golden_effects/scenes.rs` (a module of
  `tests/golden.rs`, references in `tests/golden/effects/`): a 128 x 72 `testsrc2` scene with
  fixed clip and instance ids (grain is seeded by them). The split frame and preview/export
  parity are checked pixel by pixel against offline renders on the headless preview's own device
  instead of a WARP golden, because the preview may pick a hardware adapter.
- **Preview strips** are generated by `cargo test -p engine --test effect_previews -- --ignored`
  over the committed `testsrc2` fixture (no separate sample image); `adjust` has none (it is
  neutral at its defaults).

## As built (task 0550 backend phase 1, 2026-12-09)

Model, commands, validation, schema and IPC of transitions (§4.2, §4.4, §4.5, §6) are
implemented; the render plan, compositor pass and the remaining packages are phase 2. How it works
today: `docs/architecture/02-domain-model.md` §3 and §8-§9, `05-ipc-contract.md`. Decisions where
the text above left room:

- **Where the code lives.** `Transition`, the window helpers (`before_cut` = `a`, `after_cut` =
  `b`, `window`), `active_transition(track, t)`, `allowed_durations`, `snap_duration` and
  `normalize_transitions` are in `crates/app-core/src/transition.rs`; the commands in
  `command/transitions.rs`. `Clip::handle_sample_time` and `Clip::handle_local_time` are next to
  `frame_sample_time` in `model.rs`.
- **`handle_sample_time(t_n, frame, media_len)`** takes the media's length (`None` = unknown or an
  image: no upper clamp), because the clip alone does not know it. Inside the clip it equals
  `frame_sample_time`; outside, the speed/direction mapping continues and is clamped to
  `0..=media_len - 1 flick` (held edge frame). Freeze frames return their still; colour, text and
  adjustment clips `None` (they draw without a media time). Animations not running in the handle
  is the plan's job (phase 2).
- **Minimum duration is a command rule, not an invariant.** Validation checks a positive duration,
  the adjacency, video tracks, `version >= 1`, finite params and `incoming b + outgoing a <=
  duration` per clip. Two frames (`MIN_TRANSITION_FRAMES`, exported to the UI) is kept by the
  commands, because validation must stay independent of the frame grid (a frame-rate change never
  invalidates a project).
- **Clamping never changes another transition.** `SetTransition` and `SetTransitionDuration`
  clamp to `allowed_durations`: the longest whole-frame duration whose halves fit next to the two
  clips' current other transitions. A cut where not even two frames fit is skipped by
  `SetTransition` (`invalidEdit` only when no listed clip applies) and fails
  `SetTransitionDuration` with `invalidEdit`. Requested durations round to the nearest frame.
  `SetTransition` processes its clips in timeline order, so "apply to all cuts" on short clips
  gives earlier cuts their full length first.
- **Replace rules.** `SetTransition` with a package keeps the replaced transition's duration
  unless one is given, and keeps its params only when the package id is the same. Remove
  (`effect: null`) applies to the listed clips that have a transition.
- **Commands carry the manifest data.** `TransitionChoice { effect, default_duration }` for
  `SetTransition`; `SetTransitionParam::with_defaults` takes each package's default for the
  parameter (keyed by package id, so mixed packages stay sparse). The handlers check the kind
  (`transition`), the parameter and its range; a listed clip whose transition package is missing
  fails `setTransitionParam` with `invalidEdit`.
- **`normalize_transitions` hook.** Every command that changes track contents ends with
  `timeline::finish_tracks(&mut next)` (normalize, then validate) instead of calling `validate`
  directly; `RemoveClipsOfMedia` (which did not validate) calls the normalize. A future command
  that forgets it fails validation (`InvalidResult`) rather than corrupting the project. Rules:
  drop transitions without a cut (adjacency only: after a ripple delete the left clip keeps its
  transition into whatever clip now follows; duplicating a clip on the magnetic track keeps both
  the original's and the copy's transition), then per track left to right fit each transition
  into what is left (an earlier transition keeps its length, the later one sharing a clip is
  shortened, rounded down to whole frames, dropped below two frames). A transition that fits is
  never touched, so normalize is a no-op on valid projects.
- **Split** clears the left half's transition; the right half (which ends at the old cut) keeps
  it, shortened by the normalize when it is too short. Freeze frames have none.
- **Catalogue.** `EffectCatalog::migrate` also migrates transition params. `TransitionView.missing`
  is true for an unknown package, a package of another kind, a newer version or a value that no
  longer fits (`EffectCatalog::check`).
- **Handles view.** `ClipView.handles` is `Clip::extend_room(media_len)` for video and audio media
  (unknown length: the used range only), `MAX_IPC_FLICKS` for images, colour cards and freeze
  frames; `None` off video tracks.
- **Package.** `effects/cross-dissolve` (category `basic`, 500 ms, no params, `mix(src, src_b,
  fx.progress)`); it compiles against the existing prelude (`src_b` is already bound). No preview
  strip yet.
- **Schema:** v10 → v11 (`transitions_step`, version bump only), fixture `project-v11.json`. Another
  unmerged branch also bumps to 11; whoever lands second renumbers the step and the fixture.

## As built (task 0550 backend phase 2, 2026-12-09)

The render plan, compositor pass, reader priming, the 15 transition packages, their preview
strips and goldens are implemented. How it works today: `docs/architecture/07-preview-and-render.md`
§9.3. Differences from §5 and decisions where it left room:

- **No `PlanItem`.** `RenderPlan.layers` stays a flat list (as for adjustment items in 0540): both
  sides of a transition are ordinary consecutive layers, and `RenderPlan.transitions:
  Vec<TransitionPlan { from, to, pass, after_cut }>` names them. Fetch, convert, clip effects, the
  reader lookups and the preview layout need no transition-specific code. `after_cut` (the frame
  is at or after the cut) gives `TransitionPlan::cut_layer`, the side a plain cut shows.
- **Plain cut.** A transition draws as a plain cut (the clip under the frame alone, exactly as
  without one) when its package is unknown, not of kind `transition`, of a newer version, or has a
  value that no longer fits (`EffectCatalog::check`), when a side draws nothing (media without a
  picture), and with `build_plan` (no catalogue). A shader that fails to compile shows the cut
  side for the session. `PlanOptions::bypass_looks` keeps transitions (they are not looks); the
  sides' own effects are bypassed as usual.
- **Handles and the documented degradation.** A side outside its own range samples
  `Clip::handle_sample_time(t_n, frame, len)` with `len` = the media's duration, or the clip's used
  source range when the duration is unknown (only that is known to exist, as in the handle band of
  the view). **Where the media runs out, the side holds its edge frame** (the left clip's last
  frame after the cut, the right clip's first frame before it) and the transition still runs its
  full duration and progress: a transition between two clips that use their whole media is a
  blend of two stills on either side of the cut. Pinned by the plan test
  `without_handle_media_a_side_holds_its_edge_frame` and the goldens
  `transition-dissolve-held-{25,50,75}`, which also check each frame as the exact mix of the
  sides rendered alone at their edge frames.
- **Side properties.** Visual properties and effect parameters / intensity at
  `handle_local_time` (keyframes hold); animations only inside the clip's own range; effect
  `time` and `frame` keep running in the handle (from 0 for the right side), so grain and other
  moving effects do not freeze for half the window.
- **Transition pass.** `progress` = window progress, `time` / `frame` since the window start,
  `mix` 1 (the wrapper never blends a transition with `fx.mix`, `blends()` in `fx.rs`), `seed` =
  `seed_of(left clip id, right clip id)`, the `Params` from the stored sparse params with
  manifest defaults filled in. Multi-pass transitions see side A as `src` and side B as `src_b` in
  every pass.
- **Compositor.** Side textures are transparent, render-sized pool textures; each side is drawn
  with its normal layer uniforms (so transform, crop and opacity apply), the pass runs into a pool
  texture and a whole-canvas quad draws it over the canvas at side A's place in the order. Cost
  per active transition: two side clears + draws, the package's passes and one quad.
- **Blurred background** during a transition on the main track uses the cut side; **hit-testing**
  exposes one side per transition, the selected one (B when both are), else the cut side.
- **Readers.** `scheduler::lookahead` treats a clip with an incoming transition as starting at the
  window start (`Need.starts`, its handle's first `sample_time`), also when it continues the left
  clip's source (a transition on a split point needs two readers). The left clip's reader decodes
  on into its handle. No new limits: two readers of one track count like an overlay; export
  (`max_readers` 4) opens the right side's reader at the first window frame with an exact seek.
  Offline renders go over their limit when a frame needs it (render-graph.md §4.5, task 1002).
- **Overlays are not part of a transition.** A transition belongs to its track: `flash` or
  `fade-white` colours only what that track draws, and clips on the tracks above stay as they are,
  also when they start exactly at the cut. To bring an overlay in with the flash, give it an
  animation of its own (`fade-in`) or start it later.
- **Packages** (all version 1, en + pl, `transition.defaultDurationMs` in brackets; F2.27
  parameters where they make sense):

  | id | category | parameters (default) |
  |---|---|---|
  | `cross-dissolve` (500) | basic | none |
  | `fade-black` (800) | basic | `color` (`#000000ff`) |
  | `fade-white` (800) | basic | `color` (`#ffffffff`) |
  | `wipe` (600) | basic | `direction` choice left/right/up/down (`right`), `softness` float 0..0.5 heights (0.05) |
  | `slide` (600) | slide | `direction` (`left`): B slides in over a still A |
  | `push` (600) | slide | `direction` (`left`): B pushes A out |
  | `zoom` (500) | zoom | `mode` choice in/out (`in`); 8-tap radial motion blur |
  | `blur` (600) | blur | `radius` float 0..0.15 heights (0.05); two half-scale passes of 26 taps + `fx_main` |
  | `spin` (600) | basic | `direction` choice clockwise/counterclockwise (`clockwise`); mirrored corners |
  | `glitch` (400) | glitch | `strength` float 0..1 (0.6); randomness from `fx_hash` with `fx.seed` and `fx.frame` only |
  | `flash` (400) | light | `color` (`#ffffffff`) |
  | `light-leak` (1000) | light | `color` (`#ff8c3cff`) |
  | `page-curl` (800) | other | `direction` (`left`); cylinder radius 0.12 heights, approximated from above |
  | `ink` (900) | shape | `softness` float 0..0.5 (0.08); value-noise edge with a dark rim |
  | `shape-reveal` (700) | shape | `shape` choice circle/diamond/star/heart (`circle`), `softness` float 0..0.3 (0.02) |

  The star and heart signed distance functions follow Inigo Quilez's (MIT) formulas.
- **Preview strips** (F2.26): `effect_previews` renders each transition from the `testsrc2`
  clip into the committed `image.png` (colour bars) with a 14-frame window sampled every other
  frame (progress 0, 1/7, ..., 6/7) plus the first frame after it (progress 1).
- **Tests.** Goldens `tests/golden/effects/transition-<id>.png` per package at progress 0.35 and
  six parameter variants; cross dissolve at 0.25 / 0.5 / 0.75 with and without handles; a
  headless-preview parity test (`wipe`); plan, overlay, scheduler and reader tests; the
  `t6_transition` snapshot. The ignored hardware test `playback_hw` gained the scenario
  `CUTFRAME_PLAYBACK=transitions` (jump cuts with a 1 s cross dissolve on every cut) for the two-
  reader budget of §10 on real clips; it has not been run on 4K HEVC yet.

## As built (task 0550 follow-up: one-step "apply to all cuts", 2026-12-09)

`setTransition` gained a fourth argument `params: { [key]: ParamValue } | null`
(`TransitionChoice.params: Option<ParamMap>` in `SetTransition`). When given (only with `effect`;
`params` without one is `invalidEdit`), the handler checks it against the manifest like
`setTransitionParam` (`EffectCatalog::check`: known parameters, values that fit), drops values
equal to the package default (stored sparse), and the command replaces the parameters of every
transition it sets instead of the keep/clear rule above; `{}` resets them to the defaults.
`SetTransition` fails with `InvalidValue` for a non-finite value. `null` keeps the old rule. "Apply
to all cuts" (F2.25, `applyTransitionToAll` in `ui/src/features/transitions/transitionActions.ts`)
now sends the source's effect, duration and params in one call, so it is one history entry instead
of 1 + N (one `setTransitionParam` per changed parameter). Test:
`given_params_replace_the_stored_ones_on_every_cut_in_one_entry`.

## As built (task 0570, 2026-12-10)

Video effects (F2.38-F2.43) on the clip-effect path built by 0540. Differences from and
additions to the text above:

- **Packages.** 18 new `effect` packages, version 1, each a manifest and a shader only (no Rust):
  `shake`, `zoom-pulse` (basic); `motion-blur`, `privacy-blur` (blur, with the existing
  `gaussian-blur`); `mirror`, `kaleidoscope`, `fisheye`, `pixelate` (distort); `digital-glitch`,
  `rgb-split` (glitch; `glitch` is the transition's id); `vhs`, `old-film`, `film-grain` (retro);
  `light-leaks`, `sparkle`, `glow` (light); `border`, `film-frame` (frame). Motion comes only from
  `fx.time`, `fx.frame` and `fx_hash` with `fx.seed` (§5.3). Edges: shake and zoom zoom in so no
  edge shows; the kaleidoscope mirrors back into the picture.
- **Region blur / mosaic (F2.42)** is the `privacy-blur` package, not an engine feature: two
  half-scale blur passes (skipped in `mosaic` mode), then `fx_main` puts the blurred picture or
  square cells inside an ellipse or rectangle (`center` point, `width` / `height` as fractions of
  the picture, `feather` in input heights, `invert` for the outside). The centre is a keyframable
  point, so a face can be followed by hand; there is no on-preview handle for it yet.
- **Frames (F2.43)** draw inside the clip's own picture (no `pad`): `border` (colour, width,
  rounded corners that make the clip transparent outside them, `fit` shrinks the picture inside)
  and `film-frame` (side bands with sprocket holes, the picture scaled to fit between them).
- **Stacking.** `AddEffect` replaces only instances of the packages in `replacing`; the handler
  passes the package itself for `single` ones and every package of the kind for `filter` /
  `adjust`, so a stackable effect can sit on a clip more than once.
- **`MoveEffect { r: EffectInstanceRef, index }`**: `index` is the position in the clip's whole
  `effects` list after the move (clamped). The Effects tab moves a row onto its neighbouring
  row's index, so instances of other tabs (filter, adjust, mask, key) keep their places.
- **Effect segments (F2.40)** are adjustment clips holding an effect (§4.2), created by dropping an
  effect tile on empty timeline space; nothing new in the engine.
- **Tests.** `golden_effects/video_effects.rs` finds every listed `effect` package in the catalogue
  and checks its golden at the defaults (`tests/golden/video-effects/<id>.png`) and that it changes
  the picture, so a new package needs only its reference (`CUTFRAME_UPDATE_GOLDEN=1`). Also: the
  time-driven effects change between frames, stack order matters and a disabled instance is
  skipped, the region effect leaves the outside untouched, and an effect segment changes the track
  below only during its range.
