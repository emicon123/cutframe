# Design: object removal

- **Status:** Implemented (task 0940)
- **Date:** 2026-12-28
- **Feature:** F4.03
- **Builds on:** `region-tracking.md` (the tracked object), `motion-analysis.md` §5.1 (every source frame once),
  `render-graph.md` §5 (source convert).
- **Decision records:** ADR-0016 (no model, patches), ADR-0002 amendment 2026-12-28 (patches are project media).

## 1. Goal

A small object disappears from a clip and its place shows the background, without ghosts or flicker, the same in
preview and export. It can be shown again at any time.

**Non-goals:** large objects, crowds, brush masks, removing from photos, freeze frames of photos or compounds, video
with transparency.

## 2. User flow

1. The user tracks the object (*Effects → Tracked objects → Track object*).
2. *Effects → Remove object* (or *Remove object…* in the clip menu, which brings the section into view): the object,
   the size of the replaced area (*As tracked*, *A little larger*, *Larger, for shadows*, *Much larger*: a margin of 0,
   10, 25 or 50 % of the box on every side) and *Remove from the video*. The job shows its progress and can be
   cancelled; editing goes on.
3. A toast says that it is done, and from 25 % on how much of the background was made up.
4. The list below has every removed object with an eye: show it again, or remove it again without a new run. The
   preview's *Compare* shows the original beside the result.
5. If the clip is made longer than the part worked on (1 s is spare on both sides), the row says so.

## 3. Overview

```mermaid
flowchart LR
  V[Video] -->|small, grey| P[1 Planner: camera motion, scenes]
  V -->|frames it asks for| S[2 Stages: background per scene]
  V -->|every frame| F[3 Remover::fill]
  P --> S --> F --> W[PatchWriter: FFV1 tile video]
  W --> C[RemoveObject command] --> R[convert pass draws the tile]
```

## 4. Algorithm (`vision::inpaint`)

Three passes over the same frames, so memory holds a few pictures, not the clip. Coordinates are centred and in
picture widths.

### 4.1 Registration

A frame of at most 640 px is laid over its scene's first frame: a homography plus gain and bias, found coarse to
fine with robust Gauss-Newton steps on grey values. Pixels under the object do not count, other moving things count
little. A fit is refused below 35 % overlap or a correlation of 0.8.

### 4.2 Background from other frames

- Frames the camera shows from about one place are a **scene**. A new one starts at a cut, when the zoom passes 1.5, or
  when the stage would exceed two pictures. Scenes look back up to 90 frames and fade over 8.
- The **stage** is the background behind the object's whole way through a scene. Up to 40 source frames are chosen so
  that every part is seen often; each pixel is the median of up to nine values taken outside the object.
- Several scenes are worked on in one read of the file as long as they fit in memory (`batches`).

### 4.3 Background nobody saw

What stays empty is completed from the known part of the stage: exemplar-based (Wexler et al. 2007) with PatchMatch
search (Barnes et al. 2009), coarse to fine, with a fixed seed. Because it happens once per scene, it does not flicker.

### 4.4 Fill

Per frame the stage is warped to the camera, shifted by up to 6 px (at a width of 1000) so that it meets the real picture
around the object (parallax), adjusted to the light around the object, and faded into the picture softly.

## 5. Model, storage and job

```rust
pub struct ObjectRemoval {                    // Project.object_removals, schema 25
    pub id: ObjectRemovalId,
    pub media: MediaId, pub source_hash: String,       // for other content the patch is wrong
    pub region: TrackedRegionId, pub name: Option<String>, pub number: u32,
    pub patch: MediaId,                                // project media, a video
    pub start: Time, pub end: Time,                    // media time; the patch's 0 is `start`
    pub picture: (u32, u32), pub tile: (u32, u32),     // stored pixels
    pub path: Arc<TilePath>,                           // the tile's corner over time
}
VisualProps.removals: Vec<ObjectRemovalId>    // at most 4
```

At most 256 removals per project. A removal belongs to the media, so trims, splits, speed changes and copies of the clip
keep it.

### 5.1 Patch file and job

- `media::patch`: FFV1, every frame a keyframe, in a `.mov`; 8-bit sources give 8-bit 4:2:0, deeper ones 10-bit 4:2:0, RGB
  ones planar RGB; matrix, range, rotation and timestamps are the source's. It lies in `<project name> patches` beside the
  project, or in the app's data folder until the project is saved.
- `src-tauri/src/object_removal.rs`: one job at a time, below-normal priority, the clip's used range plus 1 s on both sides,
  at most 10 minutes. The object also counts for 0.5 s before and after it was tracked. The tile has one size and moves in
  steps of 16 px.
- On cancel or failure the file is deleted and the project untouched. Content is checked again before the edit (`stale`).
- No proxy is made for a patch. In proxy mode it is drawn scaled like the video.

### 5.2 Commands

`RemoveObject` (`removeObject`) stores the patch and the removal and shows it, in place of an earlier one of the same object.
`ShowObjectRemoval` (`removeObject` / `restoreObject`) turns it on and off. Removing the video from the project takes
its removals and patches along; undo brings all back.

## 6. Rendering

`LayerContent::Video.patches` names the patch media, its sample time and its tile in stored pixels. The convert pass draws
the video, then each patch through the same shader, scissored to its tile, so rotation, colour and tone mapping are the video's.
The converted source's cache key contains the patches. The playback scheduler primes them with the video; while one is
missing the preview counts as stale, and an export waits or fails with the media error of the patch.

## 7. IPC and UI

`05-ipc-contract.md` §4.6d-3; `08-ui-architecture.md`, Remove object.

## 8. Speed

1080p30 H.264, 10 s, on 4 cloud CPU cores (no GPU), job end to end, `vision` and `engine` optimised:

| Scene | Object | Time |
|---|---|---|
| Still camera, street | 108 px | 11.7 s |
| Panning camera | 108 px | 18.1 s |
| Still camera, street | 324 px | 28.0 s |

To measure a clip on another machine: `measure_a_removal` in `src-tauri/src/object_removal/tests.rs`.

## 9. Limits

- Backgrounds that move by themselves (water, leaves, crowds) turn into their median, so they look still or smeared.
- Whatever else is inside the replaced box disappears with the object.
- Background that no frame shows is only plausible.
- Two objects in one clip are worked on independently, each on the original video: where their areas meet, one can
  show a trace of the other.
- Colour of 4:2:2 and 4:4:4 sources is 4:2:0 inside the tile.
- Not tried yet on phone footage, on a real GPU or on the owner's PC.

## 10. Tests

app-core: commands, validation, v25 fixture. vision: registration, plate and completion on synthetic scenes. engine: plan,
convert, golden test `a_patch_covers_its_own_pixels_only` (normal, sped up, rotated VFR, 10 bit). src-tauri: the job
on a moving pattern and on a plain background, cancel and retry, stale, wrong requests. Vitest:
`RemovalSection.test.tsx`. E2E: `33-object-removal`.
