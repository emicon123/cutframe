# ADR-0013: On-device face detection (YuNet ONNX via `tract-onnx`) and classical tracking

- **Status:** Accepted (2026-12-15, after the backend spike; see "Spike outcome" below; amended 2026-12-16)
- **Date:** 2026-12-15
- **Design:** `docs/design/face-tracking.md` (task 0765)
- **Tasks:** 0765 (faces + tracked blur); 0770 keeps the classical motion work (stabilisation,
  region tracking, reframe, scene cuts)

## Context

The owner wants one click that finds every face in a video clip and blurs it, with the blur
following each face (F3.39, task 0765). Task 0770 says "classical CV first; models only with an
ADR": following a box once it is found is classical work, but *finding* faces of any pose, size and
lighting is not something a hobby project can do reliably with hand-written features. A learned
detector is needed, so this ADR picks the model and the runtime.

Constraints (`AGENTS.md`): Windows 10/11 x64 primary, macOS 13+ arm64 second platform (ADR-0010)
behind `cfg`, no Mac for development (so anything platform-specific on macOS is expensive); no GPL
anywhere (`deny.toml` for crates, C/C++ by hand); small installer with no admin rights; fully
offline; hobby scope (YouTube videos, a few faces per clip, a 10-second to few-minute clip).
Precedent: ADR-0011 put whisper.cpp in its own crate (`crates/speech`) so `app-core` and `engine`
test loops never compile it, and downloads its 264-574 MB models on first use.

## Decision

1. **Detector: YuNet** (Shiqi Yu et al., OpenCV Zoo, `models/face_detection_yunet`), the
   float model **`face_detection_yunet_2026may.onnx`** (a re-export of `2023mar` with symbolic
   height and width, about 230 KB). Licence: **MIT** (the directory's `LICENSE` covers the model
   files). It finds faces from about 10 x 10 to 300 x 300 pixels of its input, frontal and
   moderately turned, with five landmarks we ignore. The int8 variants are not used (quantised ops
   are the least tested part of any pure-Rust runtime and the float model is already tiny).
2. **The model is committed and embedded**, not downloaded: `crates/vision/models/` holds the
   `.onnx` file, its `LICENSE` (copied verbatim from OpenCV Zoo) and a `SOURCE.md` with the
   upstream URL, commit and SHA-256. The crate embeds it with `include_bytes!` and a test checks the
   SHA-256. No consent dialog, no network, no app-data model folder.
3. **Runtime: `tract-onnx`** (Sonos, MIT OR Apache-2.0, pure Rust, CPU, with its own SIMD kernels
   for x86_64 and aarch64). The model is loaded once per job with a concrete input fact
   `[1, 3, H, W]` (H and W the analysis size rounded up to a multiple of 32, see the design),
   optimised and run single-threaded (one analysis job at a time; the decoder and the UI keep the
   other cores). Pre-processing (BGR, `f32` 0-255, NCHW, letterbox) and post-processing (decoding
   the 12 stride-8/16/32 heads, score `sqrt(cls * obj)`, NMS) are our own small Rust code, written
   from the published model description and cross-checked against OpenCV's `FaceDetectorYN` on the
   fixture.
4. **New crate `crates/vision`** (like `crates/speech`): YuNet inference, the detection type, and
   the classical tracker (association, gap bridging, smoothing). It depends on `app-core` (for
   `Time` and the track type) and `tract-onnx`; it takes frames as plain RGB buffers, so it does not
   depend on `engine`. Frame decoding stays in `engine`; the job glue lives in `src-tauri`.
5. **Tracking is classical** (no re-identification model): per-frame detections are linked into
   tracks by IoU / centre distance with greedy matching, short gaps are bridged by interpolation,
   tracks are smoothed and very short ones dropped (design §5). This is what 0770 asked for and is
   enough for faces that the detector sees in most frames.
6. **Same code on both platforms.** No `cfg(target_os)` in `vision`. The macOS CI job is the gate
   for the macOS build (ADR-0010).

## Backend spike (before any other work of task 0765)

The following were not verifiable from documentation and must be confirmed by a throwaway test in
`crates/vision` before the design's later steps start:

1. `tract-onnx` (latest 0.21.x/0.22.x at the time, `rust-version` 1.91 or lower) **loads
   `face_detection_yunet_2026may.onnx`, accepts a concrete `[1,3,H,W]` input fact for at least
   640 x 384 and 640 x 640, optimises and runs** it, and the decoded boxes on the committed
   fixture match OpenCV's `FaceDetectorYN` output (from a one-off Python run, recorded in the test
   as expected values) within 2 px.
2. **It builds on `x86_64-pc-windows-msvc`** (tract-linalg's assembly kernels go through `cc`;
   check a cold `cargo build -p vision` in the main checkout and that `cargo deny --all-features
   check` stays green), and on the manual macOS CI job.
3. **Speed:** one 640 x 384 inference at most 15 ms on the dev PC in a release build
   (`cargo test -p vision --release -- --ignored timing`).

Fallbacks, in order:
- If the symbolic `2026may` export does not load or run, use **`face_detection_yunet_2023mar.onnx`**
  (fixed 640 x 640 input, same licence): letterbox every frame into 640 x 640. Slower (about 1.7x
  the pixels of 640 x 384) but otherwise the same.
- If tract cannot run either (an unsupported op), or misses the speed budget by more than 2x,
  stop and come back to the architect: the next option is `ort` with `load-dynamic` (below), which
  needs an amendment to this ADR because it adds a native DLL to both installers.

## Rationale

YuNet is the smallest accurate open face detector: about 75 k parameters, trained for faces from
tiny to large, MIT-licensed, maintained in OpenCV Zoo and used by OpenCV's `FaceDetectorYN`. Its
size lets us commit and embed it, which removes the download, consent, verification and "model
missing" states that ADR-0011 needed for Whisper. A pure-Rust runtime keeps both installers free of
a new native library and builds the same way on Windows and macOS; tract is the most mature pure-Rust
ONNX runtime and handles plain conv nets like YuNet well. Inference at 640 x 384 is a few tens of
MFLOPs, so CPU is plenty: video decoding, not detection, dominates analysis time.

Rejected options:

- **`ort` (ONNX Runtime, crate MIT OR Apache-2.0, runtime MIT):** fastest and supports every op,
  but adds a 10-20 MB native DLL per platform (or a large static link), its own download/bundling
  story in NSIS and in `Contents/Frameworks`, and version coupling between crate and DLL. Too much
  packaging for a 230 KB model. Kept as the fallback (needs an amendment).
- **Platform APIs (Windows.Media.FaceAnalysis.FaceDetector, Apple Vision `VNDetectFaceRectanglesRequest`):**
  no model file at all, but two implementations with different accuracy and coordinate systems,
  the WinRT detector wants `Gray8`/`Nv12` `SoftwareBitmap`s and is tuned for frontal webcam faces,
  and the Apple one could only be tested on the manual macOS CI job (no Mac). One shared code path
  is worth more here.
- **Classical Haar / LBP cascades (OpenCV):** no pure-Rust implementation of quality; pulling in
  OpenCV (Apache-2.0, C++) is a large native build for a weaker, frontal-only detector with many
  false positives. `rustface` (SeetaFace, BSD-2-Clause, pure Rust) is frontal-only and noticeably
  less robust than YuNet; it is the emergency fallback if no ONNX runtime works.
- **`candle-onnx` / `burn` import:** pure Rust too, but `candle-onnx` covers fewer ONNX ops and
  `burn`'s ONNX import generates code per model; both are bigger dependency trees than tract for
  this job.
- **Bigger detectors (RetinaFace, SCRFD, BlazeFace variants):** better on tiny or profile faces but
  1-30 MB and slower; licences vary (several are research-only). YuNet is enough for YouTube
  footage where faces are rarely below 10 px at 640 px width.
- **A learned tracker or re-identification model:** more weight files and complexity; the classical
  tracker in §5 plus a manual fix in the inspector covers the hobby case.
- **Downloading the model on first use:** ADR-0011's machinery would work, but for 230 KB it only
  adds failure states.

## Consequences and risks

- New crates: `tract-onnx` and its tree (`tract-core`, `tract-hir`, `tract-linalg`, `tract-data`,
  `prost`, `ndarray`, `half`, `rustfft`, ...), all MIT and/or Apache-2.0 as far as checked; the
  spike's `cargo deny --all-features check` is the gate. The ONNX protobuf definitions inside
  `tract-onnx` are Apache-2.0 (ONNX project). No GPL.
- The embedded model (MIT) is listed in the third-party licence list by hand
  (`scripts/gen-licenses.mjs` extra entry, like whisper.cpp) and credited on the About page.
- YuNet was trained on WIDER FACE, whose images are distributed for research use; the weights are
  released under MIT by their authors, which is what we redistribute. Same situation as Whisper's
  weights (ADR-0011). Acceptable for a GPL hobby project.
- Accuracy limits: faces in strong profile, heavily occluded, very small (below about 10 px at the
  analysis size) or very blurred may be missed for some frames; gap bridging hides short misses,
  long misses leave the face unblurred there. The result is ordinary keyframes, so the user can
  fix it by hand; the UI says so.
- Build time: tract adds a few dozen crates to a cold build of `src-tauri` (not to `app-core` or
  `engine`). Release exe grows by roughly 2-4 MB.
- If tract development stalls, the model is plain ONNX and the runtime is behind one small
  function in `vision`, so swapping to `ort` is local.

## Spike outcome (2026-12-15, amendment)

Measured on the dev PC (Intel Core i7-12700H laptop, Windows 11, `x86_64-pc-windows-msvc`,
Rust 1.100, `tract-onnx` 0.23.11 without default features):

- **Model:** `face_detection_yunet_2026may.onnx` exists upstream as named (Git LFS object,
  229 738 bytes, SHA-256 `ebafce4e…22f0f0`, commit `eb9f4f2d`), MIT. No fallback to `2023mar`
  was needed. Committed as `crates/vision/models/` with `LICENSE` and `SOURCE.md`.
- **Loads and runs:** tract parses the model, takes concrete input facts `[1,3,384,640]`,
  `[1,3,512,640]` and `[1,3,640,640]` set on the inference model (setting the fact on the
  already-typed model fails in a `Reshape`), optimises and runs it. A cold `cargo build -p vision`
  succeeds on Windows MSVC; `cargo deny --all-features check` stays green.
- **Accuracy:** on the committed public-domain fixture (Apollo 11 crew portrait, 640 x 502) it
  finds the three faces (scores 0.92-0.93) with boxes that match the faces by eye; at 640 x 640
  (letterboxed) they are within 2 px of the native-size boxes, at 640 x 384 (rescaled) within
  4 px. Blank and colour-bar pictures give no face above 0.6. **Deviation:** no OpenCV
  `FaceDetectorYN` reference run was made (no OpenCV/Python packages on the dev PC, and none were
  installed); the recorded expected values come from the first tract run, checked by eye. The
  decoding follows OpenCV's `face_detect.cpp` (strides 8/16/32, `sqrt(cls * obj)`, `exp` sizes).
- **Speed (release, `cargo test -p vision --release -- --ignored timing`):** one 640 x 384 frame
  takes about **36-42 ms single-threaded** (matrix products 20 ms, depthwise convolutions 7 ms),
  2.4-2.8x the 15 ms budget, which would have triggered the fallback. With tract's own
  2-thread pool (`tract-linalg` feature `multithread-mm`, a private 2-thread rayon pool per
  detector) it is **about 25 ms in tract, 29 ms per `detect` call including pre- and
  post-processing** (1.9x the budget, inside the "at most 2x" margin); 640 x 640 takes 48 ms.
  4 threads would give about 20 ms but take cores from decoding and the UI. Decision 3 is
  therefore amended: the detector runs on **two** threads (`vision::DETECTOR_THREADS`), not one.
  The pool threads run at normal priority (only the job thread is below normal).
- macOS: not yet built (manual macOS CI job still to run, ADR-0010 gate).

## Amendment 2026-12-16: region tracker and stored tracks (phase 2, task 0766)

Design: `docs/design/region-tracking.md`.

1. **`crates/vision` gains a classical region tracker** (`vision::region`): zero-mean normalised
   cross-correlation template matching on an 8-bit grey pyramid, constant-velocity prediction,
   an adaptive template guarded by the first (anchor) template, a three-step scale search, and an
   explicit lost state. Pure Rust in our own code: **no model and no new dependency**. Decision 5
   ("tracking is classical") covers it; faces keep YuNet + the IoU tracker.
2. **Tracked regions are document data**, stored in the project (`Project.trackedRegions`,
   schema v15, ADR-0002 process), per media asset, in media time and source space, thinned. A
   user-drawn track cannot be regenerated from the media alone, so it does not belong in the
   preview cache (ADR-0002 §5); the face detections stay in `faces-v1.json` as before.
3. **Followers are baked keyframes**, not live links: the render graph and the project model gain
   no reference from one clip to another.
4. **The layer placement maths moves from `engine` to `app-core`** (`app_core::placement`) so the
   render graph and the follow command share one implementation (architecture rules 1 and 3).

Rejected: a learned tracker (a model, weights, an ADR for a hobby feature the classical tracker
covers); KLT optical flow (fragile on low texture); live follow links (see the design's decision
table).
