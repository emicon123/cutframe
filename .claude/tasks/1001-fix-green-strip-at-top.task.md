# Task 1001: Fix — green strip at the top of the picture

**Tier:** 1 (bug) · **Agents:** `backend` · **Depends on:** nothing
**Spec:** `docs/design/render-graph.md` §5.3, §5.4, `docs/testing-e2e.md`, `AGENTS.md`

## Why

While an AI client edited a video through the MCP connector (reported 2026-12-31), a green strip showed
at the top of the picture. Only the symptom is known: not which file, whether it was in
`capture_frame_at`, the preview or the export, nor whether an effect was on the clip.

## Investigate first

1. Ask the owner for the source file or project if it cannot be reproduced with
   `%CUTFRAME_TEST_MEDIA%`; the report mentions 25 fps footage in a 30 fps project and 9:16 framing.
2. For the affected clip compare `capture_frame_at`, preview and export, with hardware decoding and in
   software. `ffprobe -show_streams` / `-show_frames`: codec, size, coded size, cropping, rotation.
3. Rule out the content: a strip already in the file, an effect (`glitch`, `rgb-split`, `vhs`...), a
   shape or colour clip left at the edge.

**Lead from reading the code (2026-12-31, not reproduced):** Y'CbCr zeros look green, so unwritten or
padding rows of a decoded surface are the first suspect. `wrap`
(`crates/engine/src/media/d3d12.rs`) takes `visible` from `frame.width` / `frame.height` and always
starts at row 0. FFmpeg cannot apply cropping from the top or left border to opaque hardware frames
(the warning at `apply_cropping` in `libavcodec/avcodec.h`), and nothing in `crates/engine/src` reads
a crop offset. A file with a top or left conformance window would therefore show its padding rows at
the top, with hardware decoding only. Other places to check: a bottom padding row on footage rotated
by 180 degrees, proxies, and the chroma edge in `convert.wgsl`.

## Scope

- Find the cause and fix it at its source, for every path that shares it (preview, capture, export,
  proxies, thumbnails). Do not hide it by cropping or scaling the picture.
- If the lead is right: honour the top/left crop of hardware frames, or decode such streams in
  software. Check whether VideoToolbox has the same gap; Windows behaviour must not depend on it.
- A regression test that fails before the fix: a tiny fixture with the property that triggers it (for
  the lead, an H.264 or HEVC stream with a top crop, set with the `h264_metadata` / `hevc_metadata`
  bitstream filter), compared between hardware and software decoding.

## Done when

- the cause is written down in this file, with the file or stream property that triggers it
- the affected clip has no strip in the preview, `capture_frame_at` and the export
- the regression test and `pnpm check` pass
- if it cannot be reproduced, also not with a top-cropped test file: say so with what was tried, and
  ask the owner for the file instead of closing the task
