# ADR-0018: Local segmentation (MODNet and SlimSAM via `tract-onnx`) and derived mattes

- **Status:** Accepted (2026-12-29, with the changes in "Spike outcome")
- **Date:** 2026-12-27
- **Design:** `docs/design/local-cutout.md` (task 0930)
- **Extends:** ADR-0013 (runtime, `crates/vision`), ADR-0011 §4 (model download), ADR-0002 §5
  (what is not project data), ADR-0008 (effects as data)

## Context

Background removal without a green screen (F4.01), cutting out any object (F4.02) and effects that
follow a person (F4.09) all need the same thing: a **matte**, an 8-bit opacity picture per source
frame. No classical method makes one from arbitrary footage, so a model is needed. The constraints
are those of ADR-0013: offline, CPU, no new native library, no GPL, Windows first and macOS arm64
from the same code. Unlike YuNet these models are too large to embed, and a matte per frame costs
minutes and megabytes, so where it lives matters as much as how it is made.

## Decision

1. **People: MODNet** (portrait matting with soft alpha; code and models Apache-2.0 according to the
   upstream README of ZHKKKe/MODNet). It works per frame and keeps no state.
2. **Objects: SlimSAM-77-uniform** (Apache-2.0), prompted from the track of the 0766 region tracker
   and the user's brush marks. This export takes **points only**: it has no box input, and its point
   labels are 1 (keep), 0 (remove) and -10 (padding). Box corners as labels 2 and 3 do not work. The
   box is therefore turned into points (design §5).
3. **Runtime: `tract-onnx`** in `crates/vision`, as ADR-0013. Frames are independent, so the job runs
   several single-threaded plans on different frames instead of one plan on many threads.
4. **Models are downloaded on first use** with consent, resume and SHA-256, into
   `<app data>/models/cutout/`. `ModelStore` of `captions.rs` becomes a shared module. Pinned files:

   | File | Source and commit | Bytes | SHA-256 |
   |---|---|---|---|
   | `modnet.onnx` | `Xenova/modnet` `fa2fa546052fba4c08921230a26cc69a333fca12`, `onnx/model.onnx` | 25,888,640 | `07c308cf0fc7e6e8b2065a12ed7fc07e1de8febb7dc7839d7b7f15dd66584df9` |
   | `slimsam-encoder.onnx` | `Xenova/slimsam-77-uniform` `5850ab45f587c112167512ffef949107115e26a0`, `onnx/vision_encoder.onnx` | 23,276,014 | `9f8433273a6750b587779baa0cf5508111001bf7e7acfcf585d370139fd366d0` |
   | `slimsam-decoder.onnx` | same commit, `onnx/prompt_encoder_mask_decoder.onnx` | 16,557,892 | `f4514391764fbd56e08e119060d874ecd7d52994bfb1968af159e12d4943b5bb` |

5. **Mattes are derived data.** The project stores only the choice (what the matte shows, the prompt)
   and ordinary effect instances. Mattes are files in the `DerivedStore`, keyed by media content
   hash, model and prompt. They are never saved in the project, are not history, and can be made again.
6. **Background removal is an effect package**, and so are outline, glow and trail. A manifest says
   that it needs the matte; the engine binds it as a texture. There is no second render path.
7. **An export never renders without a matte it needs.** It is refused before it starts, and a frame
   that finds one missing fails the export.

## Backend spike (before the steps that depend on it)

Everything about loading, speed and quality below is **unverified** at the time of writing. The point labels in
Decision 2 were read from the exporter's and model's Python source, not tried on the pinned file. The
backend measures on the dev PC (i7-12700H, release build) and records the numbers here.

| # | Question | Pass | Otherwise |
|---|---|---|---|
| S1 | Does tract load, optimise and run MODNet with concrete inputs `[1,3,H,W]` (multiples of 32, RGB scaled to -1..1)? | runs at 672 x 384 and 384 x 672 | next model for people |
| S2 | MODNet throughput with `clamp(logical CPUs / 4, 1, 4)` single-threaded plans in parallel, at 672 x 384 | at least **5 frames/s** together: 10 s of 30 fps footage in 60 s or less | 2.5 to 5: infer every second frame and fill the rest (design §4.3). Below 2.5: next model |
| S3 | Memory of all plans together | at most 1.5 GB | fewer plans; S2 must still pass |
| S4 | Quality on `people/talking-1080p-ccbysa.webm`, 10 s, after the temporal filter | flicker metric (design §9.1) at most 2/255, and no missing body parts by eye | 896 x 512 if S2 allows; then next model |
| S5 | Does tract load both SlimSAM files, the decoder with a fixed count of 48 padded points? | encoder at most **1.5 s**, decoder at most **0.1 s**, one thread each | encoder up to 3 s: 3 keyframes/s instead of 5. Slower or not loading: next model |
| S6 | Do points made from a box select the object? | IoU at least 0.8 against a hand-drawn mask on 4 of 5 objects, no brush marks | next model |
| S7 | `cargo deny --all-features check`; the manual macOS CI job | green | stop |

**Order of fallbacks.**

- People: MODNet, then `opencv/human_segmentation_pphumanseg` (6.2 MB, Apache-2.0), then
  `onnx-community/mediapipe_selfie_segmentation` (462 KB, Apache-2.0). Both give a harder, coarser
  edge, so S4 applies to them as well.
- Objects: SlimSAM, then EfficientSAM-Ti from OpenCV Zoo (48.3 MB, one file; whether its export
  takes box corners has to be checked).
- If tract runs none of a list, stop and return to the architect. The remaining option is `ort` with
  a native library in both installers, which needs an amendment (ADR-0013 "Rejected options").

F4.01 and F4.09 depend only on the people list, so a failure on the object list does not block them.

## Rationale

MODNet gives soft alpha on hair in one pass from a small file. The interactive model needs a prompt
that moves with the object, and the 0766 tracker already gives one. Two small models that
do one thing each are easier to replace than one large one, and nobody downloads the object model
who only removes backgrounds. `tract-onnx` already ships in the product, so no new runtime is added.

Rejected:

- **Robust Video Matting:** has temporal memory, which would suit video, but is GPL-3.0. Dependencies
  stay permissive (`AGENTS.md`, ADR-0007).
- **BiRefNet-lite:** MIT, but 224 MB and heavy for a CPU.
- **`ort` or a GPU execution provider now:** packaging cost on two platforms before we know it is needed.
- **Platform segmentation APIs:** two implementations, and the Apple one cannot be tested here.
- **SAM-style video propagation with a memory bank:** a larger model for what the tracker already does.
- **Embedding the models:** 66 MB more in every installer and update for an optional feature.
- **Storing mattes in the project:** hundreds of megabytes of regenerable data in a JSON file.
- **A new `VisualProps` field for background removal with its own render pass:** `compositing.md`
  rejected this for masks, for the same reasons.

## Consequences and risks

- The first use of each kind needs the network once: 26 MB for people, 40 MB for objects. After that
  everything is offline.
- A clip needs an analysis of about its own length times the factor S2 gives. The user can edit
  meanwhile. Trims beyond the analysed part and clearing the preview cache need another run.
- Mattes share the video cache limit (`videoCacheLimitGb`) with proxies and rendered previews. Those of
  the open project are pinned.
- MODNet is trained on people near the camera. Small people, crowds and backs may fail. The object
  mode is the way out.
- Credits: MODNet and SlimSAM go into `scripts/gen-licenses.mjs` like the Whisper weights. Both
  repositories carry the Apache-2.0 licence text, and the model cards of the ONNX exports at the pinned
  commits say Apache-2.0 (read on 2026-12-29).
- `flate2` becomes a direct dependency of `engine` (MIT OR Apache-2.0, already in `Cargo.lock`).

## Spike outcome (2026-12-29)

Dev PC (i7-12700H, release build, `tract-onnx` 0.23.11), pictures from
`people/talking-1080p-ccbysa.webm`. Another build ran on the PC during part of it, so the times are upper
bounds.

- **S1 pass.** MODNet loads in 0.2 s and runs at 896 x 512, 672 x 384 and 512 x 288. By eye the matte is clean, with soft hair.
- **S2 between the limits.** At 672 x 384 one worker needs about 0.98 s per frame, 4 workers about 1.4 s each (**2.8 frames/s**
  together), 6 workers about 1.6 s (**3.8 frames/s**), 8 workers about 2.2 s (3.6 frames/s). So, as planned: **every second
  frame is inferred and the rest filled**, on `clamp(logical CPUs * 3 / 10, 1, 6)` workers. That is about 7 finished frames/s,
  40 to 50 s for 10 s of 30 fps footage. 70 % of the time is matrix products, 12 % `Resize`.
- **S5 loads, misses the speed.** The SlimSAM encoder needs 8.9 s on one thread, 4.6 s on 6 and 4.3 s on 12; the decoder 0.09 to
  0.16 s. Four attention layers over 4096 x 4096 tokens take most of it. The decoder gives three 256 x 256 candidates.
- **Decision on S5 (differs from the table).** The other listed model, EfficientSAM-Ti, attends over all tokens in every layer, so
  it is not expected to be faster (not measured). SlimSAM stays, run as **one plan on 6 threads**, with **2 keyframes per
  second**; the tracker moves the matte between them. That is about 9 times the clip's length (90 s for 10 s), as a
  background job. If it proves too slow or too coarse in use, the way out is `ort` with a GPU, in a new amendment.
- **S6 in part.** One keep point on the shirt gave the whole person as the first candidate and the shirt as the second (predicted IoU
  0.91 and 0.98), so choosing by the box matters. Five objects by hand are still to do.
- **S7:** not checked yet; it is checked with the finished job.

### Measured with the finished code (`vision::PeopleMattes`, `vision::ObjectMattes`, 2026-12-29)

Release build without LTO, no compiler running unless noted. Repeat with
`cargo test -p vision --release --test matte_real_media -- --ignored --nocapture --test-threads 1`.

- **S2 confirmed.** 10 s of the talking clip (300 frames, every second one inferred, 6 workers) take 41.4 s: 7.25 finished
  frames/s, 3.63 runs/s. The filter adds 1.9 ms per frame. (A compiler ran during the first seconds.)
- **S3 pass for people:** 475 MB committed at the peak with 6 workers, which share one set of weights. **The object model
  needs 1.64 GB** at the peak of a keyframe, slightly more than the limit that S3 set for the people model. Only one runs at a time.
- **S4 pass:** flicker **1.71** of 255 from frame to frame (worst pair 9.74). Between inferred frames only: 3.55 from the
  model, 2.60 filtered. By eye no body part is missing and hair is soft; now and then a piece of the dark door behind the
  ear or a corner of the white shirt print is wrong for a moment, and a fast head movement leaves a faint halo on filled frames.
- **MODNet outside its field:** in `talking-portrait-cc0.webm`, a man standing in a room, the man is right, but parts of an office
  chair and of other people come and go (flicker 4.46). The object mode is the way out, as expected.
- **S5, whole keyframe:** 4.9 to 5.5 s, so 10 to 11 times the clip's length at 2 keyframes per second (3.5 minutes for 18 keyframes
  while a compiler ran, 1.6 minutes without).
- **Label -10 is not neutral (differs from Decision 2 and design §5).** Padding 3 points to 48 flipped 1,090 of 65,536 mask pixels
  in one candidate and moved logits by up to 23. A real man lost his head and arms (IoU 0.72 padded, 0.94 exact). The decoder is
  therefore prepared once per number of points, without padding.
- **S6 pass, 4 of 5,** first frame, box only, against outlines drawn by hand: person 0.97, shirt 0.96, man 0.94, ceiling unit
  0.94, **plastic chair 0.63** (arms and seat are missing). By eye a small cake is right and an office chair is wrong (floor
  between its parts). Thin or open shapes need brush marks.
- **Three layouts of points instead of one (differs from design §5).** Points half way to the corners lie beside a head or a chair
  and pull the ground in. The decoder is asked about the middle only, about the design's layout and about a cross; the
  existing score chooses among all nine masks. The person rose from 0.86 to 0.96. This costs little next to the encoder.
- **Soft edge (differs from design §5).** The logits of the ground are only around -2 to -5, so a plain sigmoid showed its ghost. The
  logits are smoothed over 3 x 3 and the opacity runs from 0 to 1 between -1.5 and 1.5.
- **Objects through a clip:** the man with a moving camera, 8.6 s: shown in all 256 frames, flicker 0.97. The shirt, 4 s: shown in all
  120 frames, flicker **3.21**, above 2, because the masks of neighbouring keyframes disagree about the white and red print.
- **Steadier choice between the nine masks (differs from design §5).** Above, each keyframe chose alone by predicted IoU times the fit
  to the box, and a wrong choice showed for about a second. Now the score is also multiplied by the share of the mask that is
  fully in, of all that is not fully out (ground that came along is half-transparent), and the mean likeness (IoU, measured
  in the box) to the **first choices** of the keyframes before and after is added. A choice unlike both neighbours while they are
  alike is a miss, which is bridged. Marks still come first. Only first choices count, so a result does not depend on where a run
  is cut; `OBJECT_MARGIN` grew by 0.6 s on each side, about two more keyframes in a run. Measured with real tracks, except
  for the fixed box, at 1280 x 720 (the man at 464 x 832):

  | | Flicker before | after | Overlap with the MODNet matte, before | after |
  |---|---|---|---|---|
  | person, 10 s | 4.12 | 3.09 | 0.923 | 0.940 |
  | person, a fixed and too narrow box, 10 s | 4.09 | 2.92 | 0.857 | 0.924 |
  | shirt, 10 s | 2.36 | 1.51 | | |
  | man, 8.6 s | 0.97 | 0.95 | | |

  The five outlines did not change. The print of the shirt no longer comes and goes. **A person in front of a dark door still
  shows pieces of it** in about half of the keyframes: there two masks mostly score within 0.1 of each other, one with holes in the print and
  one with a faint sign beside the head. Removing half-transparent pieces apart from the object made this worse (flicker 3.39)
  and was left out. Brush marks, or the people model for people, are the way out.
