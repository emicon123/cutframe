# ADR-0017: Search media by content with SigLIP 2 on the CPU

- **Status:** Accepted
- **Date:** 2026-12-29
- **Design:** `docs/design/content-search.md`
- **Tasks:** 0960 (F4.22)

## Context

F4.22 finds a moment in the project's media by describing it ("dog on a beach", "rower"), locally and without a
cloud service. That needs a model that puts pictures and descriptions into one space. Open were: which weights (with a
licence that allows distribution, ADR-0007), whether they understand Polish, how they run and reach the user, and where
the index lives.

## Decision

1. **SigLIP 2 base, 32-pixel patches, 256 x 256 pictures** (Google, Apache-2.0, multilingual), 768 numbers per
   embedding, compared by cosine.
2. **Half-precision ONNX files, run in single precision by `tract-onnx`** on two CPU threads, like the face detector
   (ADR-0013): no new native library. The table of word pieces stays at half precision in memory.
3. **Downloaded once after consent, never bundled** (about 760 MB): ADR-0011 §4 applies unchanged (pinned URL, resume,
   size and SHA-256 check, deletable). The code is now shared: `src-tauri/src/model_files.rs`.
   | File | From | Bytes |
   |---|---|---|
   | `vision_model_fp16.onnx` | `huggingface.co/onnx-community/siglip2-base-patch32-256-ONNX`, commit `7efccb8` | 189 374 263 |
   | `text_model_fp16.onnx` | the same | 564 862 230 |
   | `tokenizer.model` | `storage.googleapis.com/big_vision` (Google) | 4 241 111 |

   The hashes are in `src-tauri/src/content_search.rs`. The conversion gives the same scores as our own export of
   Google's weights.
4. **The tokenizer is our own code** (`vision::semantic::tokenizer`): the merge rules of the Gemma vocabulary file, no
   new dependency.
5. **The index is derived data in the preview cache**, one small file per media content. Nothing goes into the project:
   no schema change, no undo entry, and it can be thrown away at any time.
6. **Brute-force search**: an hour of video is at most 1800 vectors, so no vector database.

## Rationale

Measured on 300 to 600 COCO val2017 photos and their captions, and with 28 everyday words in English and Polish over the same photos. R@k: the caption finds its own photo among the first
k. Words: a photo that shows it is among the first three.

| Variant | R@1 | R@3 | English words | Polish words |
|---|---|---|---|---|
| **b32-256, half precision (chosen)** | 0.81 | 0.93 | 28/28 | 28/28 |
| b32-256, 8-bit text model | 0.77 | – | – | 22/28 ("rower" and "pies" are lost) |
| b32-256, 8-bit picture model | 0.42 | – | – | – |
| b16-224, 8-bit | 0.47 | 0.65 | – | – |

| Option | Why not |
|---|---|
| 8-bit weights (half the download) | Lose what the feature is for, see the table |
| MobileCLIP | English only, and its weights come under Apple's own terms rather than an open licence |
| OpenAI CLIP | English only; its model card rules out deployed use |
| CLIP with a multilingual text model | Two models from two sources; no smaller |
| ONNX Runtime | A native library to ship and sign on two platforms for a job that runs in the background |
| GPU inference | Needs a runtime per vendor; the preview needs the GPU |
| Scene cuts as sampling points | A long shot changes without a cut (a pan, a walk); a fixed step misses nothing longer than itself |

## Consequences and risks

- One picture takes about 0.22 s on two cores of the build machine, so a video sampled every 2 s is looked through in
  about a ninth of its length. The job gives way to playback, edits and export.
- A description takes about 0.2 s, the first one 2 s more to load the text model, which then holds about 750 MB of
  memory until 90 s after the last search.
- Scores say what fits best, not whether anything fits. A fixed floor hides most wrong answers, but a word for something
  the media does not show can still bring up the nearest thing.
- Another model or sampling step changes the vectors: raise the version in the index file, and media is looked through
  again.
