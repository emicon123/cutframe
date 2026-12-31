# Design: face retouch, makeup and body reshape

- **Status:** Built (task 1040)
- **Date:** 2026-12-31
- **Features:** F4.07, F4.08
- **Builds on:** `local-cutout.md` (derived data per source frame, the job, the states), `effects.md` (packages, passes),
  `compositing.md` (mask handles), `region-tracking.md` (following an object).
- **Decision record:** ADR-0020 (face landmarks).

## 1. Goal

A talking head gets softer skin, whiter teeth, brighter eyes, a little makeup, and a changed jaw or smile, each with sliders; the
same in preview and export. The waist, the legs or the whole body inside a box get slimmer or wider.

**Non-goals:** replacing a face, generative models, online services, painting by hand, more than four faces per frame, finding
the body by itself (the user places the box or tracks an object).

## 2. User flow

1. *Inspector → Retouch → Face*: a switch for each of *Smooth skin*, *White teeth*, *Bright eyes*, *Makeup* and *Face shape*.
   Turning the first one on is an edit and starts the search for the faces, a background job with progress and *Cancel*.
   Until it is done the picture shows without retouching.
2. The sliders work at once from then on; other effects use the same faces, also those of other clips of the same media.
3. *Apply to all* puts one effect, with its values at the playhead, on every clip of the video tracks.
4. *Body → Body shape* needs no search. Its box has the handles of a mask on the preview (centre, size, rotation) and can follow a
   tracked object of the clip.
5. The packages are also in the library (*Effects → Retouch*) and in the clip's effect stack: order, eye, keyframes.
6. An export names the clips whose faces were not found yet and offers *Find faces*.

## 3. Points

`vision::FaceScanner` gets the frames of a run in order:

1. YuNet looks for faces every fifth frame, at every cut and when a face was lost, in a picture 640 pixels long.
2. For each face the landmark model runs on a square crop, turned so that the eyes are level, 1.5 times the size of the face,
   in **every** frame. The crop of the next frame comes from the points of this one. A score below the limit ends the face.
3. A mean with up to two frames on each side steadies the points. A neighbour counts less the further the point moved, so fast
   motion is not held back.

### 3.1 Which points

136 of the 478, in the order of `app_core::faces`: the outline of the face (36), outer and inner edge of the lips (20 each), the eyes
(16 each), the eyebrows (10 each), and single points (irises, nose, cheeks). They are in the upright source picture, 0 to 1.

### 3.2 Four places

A frame has room for four faces, the largest ones first; a face keeps its place while it is followed.

### 3.3 Weight

Each face has a weight from 0 to 1 that every effect multiplies its strength by. It fades over four frames where a face appears or
goes, and it goes down as a face turns into profile, where the model only guesses the far half.

## 4. Data

### 4.1 Files

A table per source frame (weight and points as 16-bit numbers) in the chunk files of the mattes: four seconds each, in
`mattes/`, keyed by the content of the media, the model version and the frame step. The rules of `local-cutout.md` §4 hold:
pinned while the project needs them, evicted oldest first, gone with *Clear cache*. The size is a few kilobytes per second.

`MatteSource::faces` keeps them apart from the mattes of people and objects. Between two frames (smooth slow motion) `mix_faces`
gives the points in between, but not for a face that jumped.

### 4.2 On the GPU

A layer with such an effect has a texture `fx_face_tex` (group 1, binding 6), one row per face: weight, the points, a box. The
shader prelude has:

| Function | Gives |
|---|---|
| `fx_face_weight(face)` | 0 when there is no such face |
| `fx_face_point(face, n)` | a point, in the UV of `src` |
| `fx_face_near(face, uv, margin)` | whether `uv` is in the box of the face: skip the rest where not |
| `fx_face_distance(face, part, uv)` | signed distance to the outline of a part (`FX_FACE`, `FX_LIPS`, `FX_MOUTH`, `FX_EYE_A`, …), in picture heights, negative inside |
| `fx_face_size(face)` | width of the face in picture heights |

Without points `weight` is 0 for all faces and every effect returns its input.

### 4.3 The job

The job of the cutouts (`src-tauri/src/cutout.rs`) with `Kind::Faces`: job kind `faceAnalysis`, its own slot, so that a cutout and a
face search may both be asked for. It waits during playback and export, starts at the playhead, keeps every finished chunk, and stores
nothing half done. The model is part of the app; there is nothing to download.

## 5. Effects

All are packages in `effects/` with category `retouch`. `"faces": true` in the manifest makes a package read the points.
`"idle": [ids]` names the parameters that do all the work: while each of them is 0 the engine leaves the package out, so the picture
stays the same to the last bit.

### 5.1 Skin, teeth, eyes

- **`skin-smooth`**: an edge-keeping blur in two half-size passes, whose radius follows the size of the face, on the skin only: inside the outline,
  away from eyes, eyebrows and lips, and where the colour is like that of the cheeks (so hair, glasses and a hand in front
  mostly stay sharp). *Skin texture* gives a part of the fine detail back.
- **`teeth-whiten`**: inside the inner edge of the lips, pixels that are bright and not red lose their yellow and get a little lighter.
- **`eye-brighten`**: inside the eyelids; the middle tones most, so the pupil stays dark and nothing burns out.

### 5.2 Makeup

`makeup`: lipstick, blush, eyeshadow and eyeliner, three colours. A colour takes the brightness of the skin under it, so shape and texture
stay. The presets of the inspector are parameter values, put on in one undo step.

### 5.3 Face shape

`face-reshape`: slim, jaw, chin, eyes, nose, smile, from -1 to 1. Each is a smooth warp in the frame of the face (turned with it, its size
as unit) that ends in nothing. Towards the edges of the picture the warp fades out as well, so no line of edge pixels is drawn out.
Straight lines close to the head bend a little.

### 5.4 Order in the stack

The points belong to the picture as filmed. `EffectCatalog::leading_before` puts a new instance behind the cutout and the other
face effects and before everything else; `face-reshape` goes last of them, so that the others still find the face where the points
say it is. The user can change the order; the effects are then off by what the ones before moved.

### 5.5 Body

`body-reshape` reads no points. Inside a box (a centre, width and height in picture heights, a rotation, as `mask`) it moves pixels across the
box: all of it, the waist or the legs. The change is largest half way to the sides and is nothing at the edge of the box. The
handles are those of the mask (`PreviewLayout.mask`; the clip's mask comes first if there are both), and
`attachTrackedRegion` keys centre and size to a tracked object.

## 6. UI

*AI → Retouch face and body…* opens the inspector with this section in view.

`RetouchSection.tsx`; `features/retouch/retouchStore.ts` mirrors `CutoutStates.faces` and holds the running job,
`retouchActions.ts` does an edit first and then `startFaceAnalysis`. All controls are switches, buttons, sliders and colour fields
that the keyboard reaches.

## 7. IPC

`startFaceAnalysis(clips)`, `CutoutStates.faces`, `EffectInfo.faces`, `ExportIssue.facesNotReady`, `JobKind.faceAnalysis`; and
`applyEffectToAll` also takes effects with `EffectInfo.faces`. See `05-ipc-contract.md` §4.6d-5a.

## 8. Timings

**Not measured on the owner's PC yet** (neither the Iris Xe nor the RTX 3070 Ti); this command prints the numbers there:
`cargo test -p engine --release --test golden -- --ignored --nocapture retouching`.

Measured on 4 cloud CPU cores without a GPU (llvmpipe), development build, 1920 x 1080, one face, read back like an export frame:

| Effects | Time per frame |
|---|---|
| none | 21 ms |
| skin / teeth / eyes | 28 / 23 / 24 ms |
| makeup | 34 ms |
| face shape | 27 ms |
| body shape | 20 ms |
| all six | 57 ms |

So all six cost 1.1 s per second of 1080p30 without any GPU.

**The search for faces**, same machine: about 0.1 s per face and frame; 6 s of 1080p30 with one moving face took 28 s in the app, about 5
times the length of the clip. It is done once per media file.

## 9. Tests

| What | Where |
|---|---|
| table, mixing, manifest fields, order in the stack | `app-core` (`faces.rs`, `effects.rs`) |
| the model on a public-domain photo of three faces, tilted heads, steadiness | `crates/vision/tests/mesh.rs`, `src/mesh/tests.rs` |
| each effect at several strengths, nothing at 0, edges of the picture, a missing table | goldens `retouch/` (`golden_effects/faces.rs`) |
| the job, cancel, points of a moving head and of a drawn one | `src-tauri/src/cutout/tests.rs` |
| the export that waits | `src-tauri/src/export/tests.rs` |
| the section, presets, states | `RetouchSection.test.tsx` |
| end to end | `e2e/specs/40-face-retouch.spec.ts` |

The goldens and the library previews use a drawn face (`drawn-face.py`), never a photo of a person.

## 10. Known limits

- A hand, a microphone or hair in front of the mouth or the eyes is painted over as if the face were in front.
- In profile the effects fade out.
- Very small faces are not found: they are looked for in a picture 640 pixels long.
- Body shape bends the background inside the box.
- Not tried on real phone footage.
