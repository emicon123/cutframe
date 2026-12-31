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

# Face landmark model

`face_landmarks_478.onnx` is the landmark model of MediaPipe's Face Landmarker (ADR-0020), converted
to ONNX. It is embedded with `include_bytes!` (`src/mesh.rs`); a test checks its SHA-256.

| | |
|---|---|
| Upstream | https://storage.googleapis.com/mediapipe-models/face_landmarker/face_landmarker/float16/1/face_landmarker.task (a zip; SHA-256 `64184e229b263107bc2b804c6625db1341ff2bb731874b0bcc2fe6544e0bc9ff`) |
| File in it | `face_landmarks_detector.tflite` (SHA-256 `c7d54204ce0448474c7f3fa9af494787c0965cbdd6f20fc72867e43046bd43d5`); the detector and blendshape models beside it are not used |
| Size | 2 538 689 bytes |
| SHA-256 | `983ecb7fc843ddac9c08584b995516a78b9e56c671d67339dd059f6213f1b5ef` |
| Licence | Apache-2.0, `LICENSE-face-landmarks.txt`; stated in the model card ["MediaPipe Face Mesh V2"](https://storage.googleapis.com/mediapipe-assets/Model%20Card%20MediaPipe%20Face%20Mesh%20V2.pdf) (2022-09-15) |
| Authors | Geng Yan, Ivan Grishchenko (Google) |

Conversion, with the numbers unchanged (outputs compared with the 32-bit file: difference 0):

```text
python -m tf2onnx.convert --opset 13 --tflite face_landmarks_detector.tflite --output wide.onnx
python convert-face-landmarks.py wide.onnx face_landmarks_478.onnx
```

Input `[N, 256, 256, 3]`, RGB `f32` 0-1: a crop 1.5 times as large as the face with the eyes level.
Outputs: 478 points (x, y in pixels of the crop, z), and the logit of "there is a face".
