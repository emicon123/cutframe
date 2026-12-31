# Task 1002: Fix — transitions under an overlay

**Tier:** 1 (bug) · **Agents:** `backend` · **Depends on:** nothing
**Spec:** `docs/design/effects.md` §4.5, §5.2, `docs/design/render-graph.md` §4.5, `docs/design/mcp-server.md` (`capture_frame_at`), `AGENTS.md`

## Cause

Found and reproduced on 2026-12-31; the lead below is right.

- **Trigger:** a frame that shows more videos than the offline renderer has readers. The capture had 2, and a
  transition between two files uses both, so the video above it was missing (it needed a file of its own: with
  the file of A or B the busy reader was shared, with a seek per frame). The export had 4, so the same
  happened from the fifth video on, and with a third reversed video in one frame.
- **Cause:** `ReaderPool::pick` found no idle reader and gave none, also to an `Exact` lookup. That became
  `FrameLookup::Missing`, and the compositor left the layer out without a word.
- **Fix:** an `Exact` lookup goes over the limit, up to 8 readers (`EXACT_READERS`, the preview's maximum), then
  reopens the reader used last, whose frame is already taken. The next frame closes what it does not need.
  If no reader thread can start, the media counts as failed: the export stops with the error, the capture
  shows the placeholder, and it is logged (`crates/engine/src/media/readers/mod.rs`).
- **Step 1:** a transition below another video, the file of clip B, a photo, a shape, a text and an adjustment
  layer, over the whole canvas at half opacity and smaller, at progress 0.25, 0.5 and 0.75: preview, capture
  options and export options give the same picture. Apart from the reader limit nothing was wrong.
- **`flash` in the owner's project:** intended look, no fault. A transition belongs to its track, so it does not
  colour the overlays above it (`docs/design/effects.md`, "As built", task 0550 phase 2). An overlay that should come out of the flash
  gets an animation of its own.
- **Tests:** `videos_above_a_transition_are_never_left_out` and
  `a_transition_below_an_overlay_is_the_same_in_preview_capture_and_export` (`tests/golden_effects/transitions.rs`),
  both fail without the fix, and two pool tests in `media/readers/tests.rs`.

## Why

While an AI client edited a video through the MCP connector (reported 2026-12-31), transitions on a track
looked wrong while an overlay lay above them. Only the symptom is known. The client saw the video
through `capture_frame_at`, so the fault may be in the capture alone.

## Investigate first

1. Build main track clip A, transition, clip B with an overlay on top: once a video, once a photo, a
   shape, a text and an adjustment layer; full screen with opacity below 1, and smaller than the canvas.
2. At progress 0.25, 0.5 and 0.75 compare the preview, `capture_frame_at` and an exported frame.
   Use different media for A, B and the overlay, then the same media.
3. An opaque full-screen overlay hides the transition below it by design; that is not the bug.

**Seen in the owner's project (2026-12-31, export only, cause not investigated):** main track clip A,
`flash` transition, clip B; a smaller overlay video, with a `zoom-in` animation, and two shape lines
start exactly at the cut. The `flash` whitens only the main track. At the cut the canvas is white while
the overlay and the lines are already drawn at full strength on top, so they pop in instead of coming out
of the flash. No layer was missing in the export. This follows from drawing a transition as a layer
below the overlays; decide whether that is the reported fault or the intended look. A, B and the
overlay are three videos in one frame (B and the overlay use the same file), which is also the case
of the `capture_frame_at` reader limit below.

**Lead from reading the code (2026-12-31, not reproduced):** `render_frame` in
`src-tauri/src/mcp/handlers.rs` makes its renderer with `max_readers: 2` (the export has 4, the preview
up to 8). A transition between two files already uses both. In `ReaderPool::pick`
(`crates/engine/src/media/readers/mod.rs`) a third video then finds no idle reader and gets `None`,
which becomes `FrameLookup::Missing`, so a layer has no picture although the edit is right. The export
has the same limit from the fifth video on. By reading alone, `build_plan` and the compositor draw a
transition as an ordinary layer below the overlays; no fault was found there.

## Scope

- Find the cause and fix it for every path that shares it. If the lead is right: an `Exact` render must
  never silently lose a layer because of the reader limit. Either size the limit by the videos visible
  in that frame, or let `Exact` go over it or reuse a reader after its frame was taken. Fix the
  capture and the export's fifth video together, and keep the memory budget of `performance.md`.
- Log or report a layer that an offline render could not draw, instead of leaving it out silently.
- Regression tests that fail before the fix: a transition between two videos below a third one in the
  offline renderer with the options of the capture; the same with more videos than the export's limit.

## Done when

- the cause is written down in this file
- the cases of step 1 look the same in the preview, `capture_frame_at` and the export
- the regression tests and `pnpm check` pass
- if nothing can be reproduced beyond the reader limit, say so and ask the owner for the project
