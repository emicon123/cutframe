# ADR-0012: Animated WebP decoding outside FFmpeg

- **Status:** Accepted
- **Date:** 2026-12-07
- **Design:** `docs/design/stickers-shapes.md` (task 0600); frame in `docs/design/effects.md` §5.1, §5.3
- **Tasks:** 0600

## Context

Task 0600 adds own stickers (F2.73): PNG, animated GIF, APNG and animated WebP. GIF and APNG already
probe and decode as `MediaKind::Video` through FFmpeg (the GIF/APNG demuxers in libavformat emit
one frame per image). Animated WebP does not: the pinned FFmpeg 7.1 has no animated WebP demuxer or
decoder, so its `webp_pipe` (`avformat/img2dec.c`) reads the still-image chunks and reports a
0 x 0 stream ("image data not found"). An animated WebP therefore fails to import today, and FFmpeg
9 is the first release with the animation support (task 0860 targets FFmpeg 8.x / `rsmpeg` 0.18, so
that route is at least a release away). Animated WebP is the common sticker format exported by
messaging apps and browsers, so dropping it would gut the feature.

Constraints: LGPL-only, dynamically linked FFmpeg; no GPL crate or C code; Windows 10/11 x64 primary
and macOS 13+ arm64 second platform, with no extra packaging steps on either; the hobby scope argues
against carrying a large new code surface.

## Decision

1. **Decode animated WebP with the pure-Rust crate `image-webp` 0.2** (MIT OR Apache-2.0,
   `#![forbid(unsafe_code)]`), pinned in the workspace and used only by
   `crates/engine/src/media/webp.rs`.
2. **FFmpeg keeps every other format.** The probe sniffs RIFF/WEBP plus the `VP8X` animation flag and
   the `ANIM`/`ANMF` chunks. A hit bypasses FFmpeg; everything else (still WebP, GIF, APNG, video)
   takes today's FFmpeg path. A file that sniffs as an animation but fails to decode is `Damaged`;
   a still WebP returns `None` and falls through, never `Damaged`.
3. **An animated WebP is a `MediaKind::Video` asset** with `container: "webp"`,
   `MediaInfo::animated = true`, a synthesised average `frame_rate` and no audio. It is not a new
   media kind: import, trim, split, relink, loop sampling and export treat it like an animated GIF.
4. **Decode once, sample by time.** The whole animation is decoded into a frame list of the existing
   `CpuFrame` (packed RGBA8, straight alpha; `image-webp` composites the canvas itself and returns
   RGB when the animation has no alpha, which we expand). Each frame is wrapped once in the existing
   `FrameRef`; `ReaderPool` caches the list per media (LRU, 4 animations / 128 MiB) and the
   compositor, scheduler and export see ordinary frames. No new render path.
5. **Budgeted and cancel-aware:** at most 1024 frames, 4096 x 4096 per frame, 128 MiB decoded and
   10 minutes per loop; a zero per-frame duration is floored at 10 ms (the spec allows 0, browsers
   clamp it) so a loop length is always positive. `set_memory_limit` is not trusted alone because
   the crate's own docs say some allocations ignore it.
6. **Temporary surface, with a deletion plan.** When FFmpeg 9 and an `rsmpeg` that exposes it make
   the FFmpeg path work, delete the probe branch, `media/webp.rs` and the `ReaderPool` map. The loop
   model (`ClipSource::Media::loop_len`) and `MediaInfo::animated` stay: they serve GIF, APNG and
   WebP alike.

## Rationale

One small, safe, permissively licensed crate behind an existing seam (the probe plus
`FrameProvider::video`) buys the format now without touching FFmpeg's build, the installer or the
render graph, and the code is pure Rust so Windows and macOS behave identically.

Rejected options:

- **Wait for FFmpeg 9 / `rsmpeg` 9** (task 0860 is 8.x): animated WebP stays unimportable for at
  least this release, and the most common sticker format is missing from the sticker feature.
- **Declare animated WebP out of scope (GIF/APNG only):** fails F2.73 for the format users actually
  get from messaging apps; the feature would look broken on real stickers.
- **Bind `libwebp` (BSD-3) through FFI or `libwebp-sys`:** a second C library to build, link and
  ship on two platforms plus CI, with `unsafe` FFI and an installer/DLL story, for one decoder; it
  also brings a second copy of code FFmpeg will eventually ship.
- **Hand-written RIFF/VP8/VP8L/VP8X decoder:** a lossy intra-frame video decoder is a large,
  security-sensitive project; the crate already implements it without `unsafe`.
- **Transcode the WebP to GIF/APNG or a video on import:** the pinned FFmpeg cannot decode the
  animation either, so there is nothing to transcode from.
- **Use the `image` crate's WebP support:** it is a wrapper over `image-webp`; depending on the
  small crate directly avoids pulling `image`'s whole codec set.
- **OS decoders (WIC on Windows, ImageIO on macOS):** WIC on Windows 10 has no animated WebP codec,
  and two OS-specific `unsafe` COM/CoreFoundation paths would diverge and be untestable on the dev
  machine (no Mac); golden frames would differ per OS.

## Consequences and risks

- New dependency: `cargo deny --all-features check` and the generated licence list (`pnpm
  gen:licenses`, About) must list `image-webp`; no C code, no installer or FFmpeg change, macOS
  builds it unchanged.
- A second decoder behind the probe: the sniff must be exact. A mis-sniff either sends a real
  animation to FFmpeg (0 x 0 import error, the current failure) or marks a still as damaged. The
  sniff is chunk-table only and covered by fixtures for still WebP, animated WebP, GIF and APNG.
- First use of an animation decodes the whole file on the asking thread, so one preview frame can
  stall; the caps bound it (128 MiB / 1024 frames) and the fallback, if it ever shows, is the
  existing reader-thread queue, not a new architecture.
- No seeking inside an animation and no hardware decode: frames stay in RAM and are sampled by
  time, which is right for stickers (a few hundred KB, a few hundred pixels) and keeps export
  bit-exact (`FetchPolicy::Exact`).
- `image-webp` is pre-1.0: an upgrade may change its API. The surface is one small module, and a
  golden frame pins the compositing (disposal, blending, alpha) so a regression is caught.
- Removal is deliberately cheap: probe branch, module and cache map, marked in the design's task
  list so the next FFmpeg bump deletes them instead of keeping a second path alive.
