# ADR-0020: Face landmarks (MediaPipe Face Mesh V2 via `tract-onnx`) as derived data

- **Status:** Accepted
- **Date:** 2026-12-31
- **Design:** `docs/design/face-retouch.md` (task 1040)
- **Extends:** ADR-0013 (runtime, YuNet), ADR-0018 §5 to §7 (derived mattes), ADR-0008 (effects as data)

## Context

Retouching a face (F4.07) needs to know where the skin, the lips, the teeth, the eyes and the jaw are in every
frame. YuNet gives a box, two eye points, the nose and the mouth corners: enough to hide a face, too little to colour lips
without colouring the skin beside them, or to move a jaw line. The constraints are those of ADR-0013: offline,
CPU, no new native library, a free licence that is documented, no paid service.

## Decision

1. **Model:** the landmark model of MediaPipe's Face Landmarker (478 points). Its model card says "Licensed under
   Apache License, Version 2.0". Source, hashes and the conversion to ONNX: `crates/vision/models/SOURCE.md`. The
   weights are stored as 16-bit floats, as upstream; the converted model gives the same numbers.
2. **Runtime:** `tract-onnx` in `crates/vision`, as ADR-0013. YuNet finds the faces, the model runs on a turned crop
   of each and follows it from frame to frame.
3. **Embedded, not downloaded.** 2.5 MB is a tenth of the smallest model that ADR-0018 downloads. The task proposed a download with
   consent; an embedded file needs no dialog, no network and no code that verifies and deletes it.
4. **The points are derived data like mattes**, in the same store and the same files: a table of 136 of the
   points per source frame, in four-second chunks, keyed by the content of the media file and the model. Not in the project,
   not in the history. Eviction, pinning, clearing the cache and "is it prepared" work as they do for mattes.
5. **Retouching is a set of effect packages.** A manifest says `"faces": true`; the engine binds the points as a texture and
   gives the shader functions to read them. There is no second render path, so preview and export agree.
6. **An export never renders without points that it needs**, as ADR-0018 §7.

## Rationale

Rejected:

- **Masks from the YuNet box and skin colour:** no lips or eyelids, and it fails on skin that has the colour of the wall.
- **dlib's 68 points:** the weights were trained on iBUG 300-W, whose licence excludes commercial use (README of `dlib-models`).
- **InsightFace landmarks:** the pretrained models are for non-commercial research only (README of `insightface`).
- **Points as keyframes in the project**, as region tracks are: 272 numbers per frame and face in a JSON file.
- **Running the model while drawing:** the preview would wait for the CPU, and the export would steady the points
  with other neighbours than the preview.

## Consequences and risks

- The installer grows by about 2.4 MB.
- A face has to be looked at first; the time per frame is in the design, §8.
- The far half of a face in profile is guessed by the model. Effects fade out there (design §3.3).
- A hand in front of the face is painted as if it were skin: the model does not know about it.
- The points do not identify a person: the model card says they "do not provide facial recognition or
  identification and do not store any unique face representation". It reports an evaluation over 17 geographic regions.
