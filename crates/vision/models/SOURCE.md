# YuNet face detection model

`face_detection_yunet_2026may.onnx` is copied unchanged from OpenCV Zoo
(ADR-0013). It is embedded into the app with `include_bytes!` (`src/detect.rs`); a test checks
its SHA-256.

| | |
|---|---|
| Upstream | https://github.com/opencv/opencv_zoo/tree/main/models/face_detection_yunet |
| File | `models/face_detection_yunet/face_detection_yunet_2026may.onnx` (Git LFS object) |
| Commit | `eb9f4f2d4b79b58e5513b5d25d5f0243a8357bf4` (2026-08-12; the file was added in `26cc381e4d2594bb9f47a26eb8fd96c94a13660d`, 2026-05-22) |
| Size | 229 738 bytes |
| SHA-256 | `ebafce4e3c118d6554634be5c27ab333b4c047a9a8c3faf1d7cf93101c22f0f0` (equals the LFS `oid`) |
| Licence | MIT, `LICENSE` in this folder (copied verbatim from the upstream directory, whose README says all files in it are MIT) |
| Authors | Shiqi Yu, Wei Wu, Hanyang Peng (YuNet: a tiny millisecond-level face detector, Machine Intelligence Research 20(5), 2023) |

The model is the float YuNet re-exported with symbolic input height and width (`[1, 3, H, W]`,
BGR `f32` 0-255). Outputs: `cls_{8,16,32}`, `obj_{8,16,32}`, `bbox_{8,16,32}`, `kps_{8,16,32}`
(the landmarks are not used). The weights were trained on WIDER FACE (see ADR-0013, Consequences).
