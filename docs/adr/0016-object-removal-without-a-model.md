# ADR-0016: Object removal without an AI model

- **Status:** Accepted
- **Date:** 2026-12-28
- **Design:** `docs/design/object-removal.md`
- **Tasks:** 0940 (F4.03); amends ADR-0002 (patches are project media)

## Context

F4.03 takes a small object (a sign, a bin, a passer-by) out of a clip, locally and without a cloud service. The
task asks to choose between a local inpainting model and a classical fill, and to decide where the mask comes
from, how the result is kept, and how preview and export show the same.

In video the background behind a small object is rarely unknown: the object or the camera moves, so other frames
show it. A single-image model cannot use that and paints every frame anew.

## Decision

1. **Classical fill, no model, no download.** Own code in `crates/vision` (`inpaint`): frames are registered with a
   homography, the background is the median of up to nine frames that show it, and only what no frame shows is
   made up from the surroundings (PatchMatch), once per scene and not per frame. No new dependency.
2. **The mask is a tracked object** (F3.38, a box per frame) and a margin. No second way to draw masks.
3. **The result is a patch:** a small lossless video (FFV1, 4:2:0 or RGB, in QuickTime) of the tile that changes,
   with the source's own matrix, range, rotation and timestamps. It is ordinary project media, so it is saved,
   collected and relinked like footage.
4. **The convert pass draws it** over the source before anything else. Preview, export, render cache, retiming and
   effects then need to know nothing about it.
5. **Making it is a background job;** showing and hiding the result is a plain, undoable edit.

## Rationale

| Option | Why not |
|---|---|
| Single-image model (LaMa class, Apache-2.0 code) | A download of up to about 200 MB with consent; works on one picture at a time, so the fill flickers unless it is stabilised with the same registration we need anyway; slow on a CPU at the size of a 1080p tile. It could replace the made-up part (§4.3 of the design) later without touching anything else |
| Video model (ProPainter class) | Non-commercial licence, which GPL-3.0 distribution (ADR-0007) does not allow; by its own table 19 to 28 GB of GPU memory at 720p |
| Fill at render time in a shader | Needs many decoded frames per shown frame; preview and export would have to agree on their order |
| Whole replaced video instead of a patch | Files as large as the footage, and a second lossy generation or huge lossless files |
| Patch in the preview cache | Clearing the cache or opening the project elsewhere would bring the object back (ADR-0002, same reason as motion paths) |

No model was run for this decision: the build environment could not reach the model hosts. The quality of the classical
fill was measured on natural footage with objects pasted in, so that the true background was known: 30 to 42 dB
PSNR where other frames show the background, 23 dB with a fast camera, 16 dB where everything had to be made up
(plausible, not equal).

## Consequences and risks

- FFmpeg must have the `ffv1` encoder and the `mov` muxer; both are native and LGPL. The encoder check and the
  macOS FFmpeg build test for them.
- Patch files take space beside the project: they stay as long as their video is in the project, so that undo, redo
  and "show again" need no new run.
- Large objects, crowds, water and foliage are beyond the method. The app says how much of the background was made up.
- An older app cannot open projects of schema 25.
