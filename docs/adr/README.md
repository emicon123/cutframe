# Architecture Decision Records

One file per decision: `NNNN-kebab-case-title.md`, numbered sequentially and never renumbered.
A superseded ADR stays in place with `Status: Superseded by ADR-NNNN`. A smaller change to an
accepted ADR is an amendment: a dated note on its Status line plus an `Amendment YYYY-MM-DD` section
at the end; the original text is kept and marked historical rather than rewritten.

Sections: Status, Date, Context, Decision, Rationale (incl. rejected options), Consequences and risks.

| ADR | Title | Status |
|---|---|---|
| [0001](0001-tech-stack.md) | Tech stack: Rust + Tauri 2 + React 19 + wgpu | Accepted (amended 2026-11-22, 2026-11-30, 2026-12-27) |
| [0002](0002-project-file-format.md) | Project file format and schema migrations | Accepted (amended 2026-11-22, 2026-12-25, 2026-12-28) |
| [0003](0003-ipc-conventions.md) | IPC conventions | Proposed |
| [0004](0004-threading-and-model-ownership.md) | Threading and model ownership | Accepted (amended 2026-11-22) |
| [0005](0005-preview-presentation-per-platform.md) | Preview presentation per platform | Accepted (amended 2026-11-22, 2026-11-29, 2026-11-30) |
| [0006](0006-edit-transactions.md) | Edit transactions for gestures and compound edits | Accepted |
| [0007](0007-project-licence.md) | Project licence: GPL-3.0-or-later | Accepted |
| [0008](0008-effects-as-data.md) | Effects as data: packages, references and migrations | Accepted |
| [0009](0009-text-rendering.md) | Text rendering: shaping, rasterisation and fonts | Accepted |
| [0010](0010-macos-second-platform.md) | macOS as a second platform | Accepted |
| [0011](0011-speech-to-text.md) | Local speech-to-text for auto captions (whisper.cpp via whisper-rs, CPU) | Proposed |
| [0012](0012-animated-webp-decoder.md) | Animated WebP decoding outside FFmpeg (`image-webp`) | Accepted |
| [0013](0013-face-detection-and-tracking.md) | On-device face detection (YuNet ONNX via `tract-onnx`) and classical tracking | Accepted (amended 2026-12-16) |
| [0014](0014-colour-pipeline-precision.md) | Colour pipeline: working space, precision and output dither | Accepted |
| [0015](0015-ffmpeg-8-1.md) | FFmpeg 8.1 with `rsmpeg` 0.18 | Accepted |
| [0016](0016-object-removal-without-a-model.md) | Object removal without an AI model | Accepted |
| [0017](0017-search-media-by-content.md) | Search media by content (SigLIP 2 via `tract-onnx`, CPU) | Accepted |
| [0018](0018-local-segmentation-and-mattes.md) | Local segmentation (MODNet and SlimSAM via `tract-onnx`) and derived mattes | Accepted |
| [0019](0019-local-video-upscaling.md) | Local video upscaling (a compact 2x model on our own wgpu compute runtime) | Accepted |
| [0020](0020-face-landmarks.md) | Face landmarks (MediaPipe Face Mesh V2 via `tract-onnx`) as derived data | Accepted |
