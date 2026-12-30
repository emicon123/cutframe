# Task 1290: Lottie animation import and render (user-licensed animations)

**Tier:** 5 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `0600` (stickers/shapes, alpha compositing), `0560` (render graph/alpha), `0700` (jobs/cache), `1270` (licence/provenance)
**Coordinate with:** `1280` (licensed libraries can supply Lottie files), `1240` (templates), `1250` (stylised looks), `1220`
**Spec:** `docs/feature-catalog.md` (`F2.117`, related `F2.73`, `F2.72`), `docs/design/stickers-shapes.md`, `docs/adr/`, `AGENTS.md`

## Why

Paid animation and icon libraries (LottieFiles, icon packs, Canva/Figma exports, creator
subscriptions) distribute vector animations as Lottie/Bodymovin JSON. Cutframe can already import
own GIF/APNG/WebP stickers, but not Lottie — a popular short-form format for animated arrows,
callouts, text-like badges and transitions. With a permissively licensed renderer, users can import
the animations they downloaded under their own licence, with alpha, looping and preview = export,
with no bundled animations and no marketplace.

## Features

- [ ] `F2.117` Import and render Lottie/Bodymovin JSON animations as overlay/sticker clips with
  alpha, loop length, frame-rate adaptation, preview = export and licence/provenance metadata.

## Scope

### Architect first

Write `docs/design/lottie.md` and record the dependency decision:

- Renderer audit: pick a library/algorithm compatible with the project's licence policy (LGPL-only
  FFmpeg, permissive dependencies via `cargo-deny`) and buildable on Windows primary/macOS arm64;
  check whether a statically linked Rust/C++ renderer (e.g. ThorVG/rlottie/Skia Skottie) or an
  own rasterizer for a subset fits best, with binary size and licence review. No GPL code, no
  network, no browser runtime unless bundled legally and justified; if no acceptable renderer
  exists, stop and report.
- Rendering strategy: rasterize vector frames into the existing cached frame/image sequence or
  sticker pipeline with lazy background cache job (progress/cancel/resume), or real-time raster —
  choose based on memory/CPU and preview/export parity; frame timing snapped to project fps, loop
  semantics (`loop_len` like animated stickers), trim/stretch, compositing with existing alpha,
  transform/keyframes/animations. No pixels over JSON IPC.
- Supported Lottie subset and limits: shapes, paths, fills/strokes, gradients, transforms, trim
  paths, masks/mattes (if supported), precomps, images, basic layer parenting; decide clearly what
  is unsupported (JavaScript expressions must never execute; fonts may fall back or reject; video
  layer/effects/third-party extensions rejected or warned), file size/complexity limits and
  validation of untrusted JSON. Document how an unsupported file behaves (clear error, no crash).
- Model/import: how a Lottie file enters the media bin/clip model (animated sticker-like media with
  cached sequence vs new source kind); schema migration only if needed, undoable placement, project
  save/reopen/collect keeps the original JSON or cached frames, relink/missing-file behaviour.
- Provenance/licence: record source/user licence metadata via `1270` when available; no bundled
  animation samples beyond a tiny self-authored test fixture.

### Backend

- Lottie validator/parser, renderer integration, background raster/cache job with progress/cancel,
  frame cache keyed by file hash + size/fps; error types for malformed/unsupported/too-large files;
  preview/playback/export use the same raster path (golden parity); sticker-like clip behaviour
  (loop, transform, animations); project asset collection includes needed cache/source; tests with
  small self-authored fixtures (shapes, gradient, trim path, mask/matte if supported, alpha
  overlay, looping, cancellation), unsupported-expression rejection and malformed JSON handling;
  performance measurement on 1080p30; `pnpm bindings` for any IPC; no network.

### Frontend

- Import Lottie via media bin `+` / File import / *Add sticker* (file filter), media item thumbnail
  and Animated badge, duration/loop handling like animated stickers, inspector/source info with
  dimensions/fps/loop and unsupported-feature notice; provenance/licence badge and copy action;
  `1280` picker can import `.json` Lottie files returned by a licensed library. PL/EN strings;
  Vitest for import/status/duration UI; e2e with a tiny self-authored fixture (import, place,
  loop, export); manual check with a user-licensed real animation (not committed).

## Non-goals

- No Lottie authoring/editor, no After Effects/Premiere project import, no JavaScript expression
  execution, no streaming from lottiefiles.com or any provider without `1280`, no bundled/paid
  animations.
- No new animation system for clips beyond using the existing sticker/clip animation, transform and
  keyframe machinery.
- No support for every Lottie feature at once; unsupported features are documented and rejected or
  rendered with a visible fallback as the architect decides.

## Done when

- A self-authored Lottie fixture with shapes, gradient, trim path and mask/matte imports, appears
  in the media bin, places as an animated overlay, loops seamlessly, survives save/reopen/collect
  and renders identically in preview and export (golden frames with alpha).
- A malformed file or one using unsupported expressions/features is rejected with a clear message
  and changes nothing; an oversized file is refused; no scripts execute; no network is used.
- A real user-licensed Lottie animation (manual check, not committed) renders usefully on Windows
  at 1080p30 with measured cache time and preview/export memory reported.
- Tests/goldens/fixtures added; `pnpm check` passes; `pnpm bindings` committed; `F2.117` and related
  notes updated in `docs/feature-catalog.md`; PL/EN complete; architecture rules in `AGENTS.md` hold
  (data/effects as data, shared render graph, no frames over JSON IPC, licence audit recorded).
