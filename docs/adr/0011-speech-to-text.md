# ADR-0011: Local speech-to-text for auto captions

- **Status:** Proposed
- **Date:** 2026-11-30
- **Design:** `docs/design/captions.md` (task 0710); frame in `docs/design/effects.md` §4.7, §12.1

## Context

Task 0710 adds auto captions (F3.01, F3.04): the user picks a language (Polish first, auto-detect
allowed), the app transcribes the timeline's sound into caption clips with **per-word** start and
end times for the karaoke highlight. Constraints from `CLAUDE.md`: Windows 10/11 x64 only,
offline after setup, no GPL anywhere (`deny.toml` covers crates; C/C++ code is checked by hand),
an installer that stays small, a hobby scope (one user, YouTube videos and Shorts). Still open:
which recogniser, how it is built on the dev machine and in CI (`windows-latest`), which model and
how it reaches the user, CPU/GPU, how word times are obtained and how good they are.

## Decision

1. **Recogniser: whisper.cpp through `whisper-rs` 0.16** (crate: Unlicense; whisper.cpp and ggml:
   MIT), **CPU only**, statically linked into the app (`whisper-rs-sys` builds whisper.cpp with
   CMake, `BUILD_SHARED_LIBS=OFF`; no extra DLL to ship). It lives in a **new crate
   `crates/speech`** so `app-core` and `engine` test loops never compile whisper.cpp.
2. **Portable CPU build.** ggml defaults to `GGML_NATIVE=ON` (`-march=native`), which would make a
   CI-built installer use the CI runner's instructions (AVX-512) and crash elsewhere. A new
   `.cargo/config.toml` `[env]` sets `GGML_NATIVE=OFF`, `GGML_AVX=ON`, `GGML_AVX2=ON`,
   `GGML_FMA=ON`, `GGML_F16C=ON`, `GGML_AVX512=OFF` (whisper-rs-sys forwards `GGML_*` variables
   to CMake). The baseline is AVX2 + FMA (Intel Haswell 2013+, AMD Zen / Excavator+).
   `start_transcription` checks `is_x86_feature_detected!("avx2")` and `("fma")` first and fails
   with `unavailable` instead of crashing. OpenMP stays off (whisper-rs default; ggml's own thread
   pool is used).
3. **Two models, downloaded on first use, never bundled:**

   | Choice (UI) | File (ggml, from `huggingface.co/ggerganov/whisper.cpp`) | Bytes | SHA-256 |
   |---|---|---|---|
   | `accurate` (default) | `ggml-large-v3-turbo-q5_0.bin` | 574 041 195 | `394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2` |
   | `fast` | `ggml-small-q8_0.bin` | 264 464 607 | `49c8fb02b65e6049d5fa6c04f81f53b867b5ec9540406812c643f177317f779f` |

   URLs are `https://huggingface.co/ggerganov/whisper.cpp/resolve/<commit>/<file>` with the
   repository commit pinned in code next to the table (the backend spike records the commit whose
   LFS pointers carry exactly these sizes and hashes; values above read from the LFS pointers on
   2026-11-30). Multilingual models only (the `.en` ones cannot do Polish).
4. **Download into app data with consent, resume, cancel and verification.** Files go to
   `<app_data>/models/whisper/<file>`; the transfer writes `<file>.part`, resumes with an HTTP
   `Range` request after a cancel or a broken connection, verifies size + SHA-256 when complete and
   only then renames to the final name (a mismatch deletes the part file, error `modelRejected`).
   The UI asks before the first download of each model (size shown); `start_transcription` never
   downloads without `allow_download: true`. After the file exists the feature is fully offline.
   The HTTP client is the `reqwest` 0.13 already in the dependency tree (via
   `tauri-plugin-updater`), with the same TLS features, so no second TLS stack is added.
5. **Language:** a whisper language code (`"pl"`, `"en"`, ...) or `None` = auto-detect (whisper's
   own detection on the first 30 s). Translation to English is not offered.
6. **Word times: whisper token timestamps with DTW alignment.** The context is created with DTW
   enabled for the model's preset (`LargeV3Turbo` resp. `Small`); `FullParams` sets
   `token_timestamps = true`. Tokens are grouped into words in `speech` by a pure function: a word
   starts at a token whose bytes begin with a space (or at a segment start); special tokens
   (id >= EOT) are skipped; the word's bytes are concatenated **before** UTF-8 decoding (BPE
   tokens can split a Polish letter such as "ż" across two tokens); start = DTW time of the first
   token (fallback `t0`), end = start of the next word or the segment end. Times are 10 ms units
   converted exactly to flicks (`x 7 056 000`). Expected accuracy is about +-100-200 ms per word,
   enough for a highlight that follows speech; the user can retime lines in the caption editor.
7. **Audio input:** the timeline mix (muted tracks stay silent, so a music track can be muted for a
   cleaner transcript) rendered by the engine's offline mixer and resampled to **16 kHz mono f32**
   with FFmpeg's `swresample` (LGPL, already linked). At most 60 minutes per run (about 230 MB of
   samples); longer timelines fail with `invalidEdit` before any work.
8. **Threads and priority:** one transcription at a time on a dedicated below-normal thread
   (`JobManager::start_dedicated`), whisper with `min(available_parallelism, 8)` threads,
   cancelled through whisper's abort callback reading the job's cancel flag; progress from the
   progress callback.
9. **CPU budget:** a 5-minute Polish clip on a typical 6-8 core AVX2 desktop: `accurate` within
   5 minutes (real-time factor <= 1), `fast` within 90 seconds. Measured by the ignored test
   `cargo test -p speech --test timing -- --ignored`. If `accurate` misses its budget on the
   reference machine, the default becomes `fast` (no other change).

## Rationale

whisper.cpp is the most widely used local recogniser with good Polish accuracy, word-level
timestamps and quantised models that run acceptably on a CPU; `whisper-rs` is a thin, maintained
binding with permissive licences. Its build needs (MSVC, CMake, libclang for bindgen) are already
present: MSVC and libclang 20.1.8 are required by `rsmpeg` today, CMake ships with the Visual
Studio Build Tools and with `windows-latest`. Polish quality drives the model choice: Whisper's
small model makes clearly more errors on Polish than large-v3; large-v3-turbo keeps the large
encoder (near large-v3 quality) with a 4-layer decoder (much faster decoding), and q5_0
quantisation halves its size with little loss. `small` q8_0 stays as the quick option for slow
PCs or rough drafts.

Rejected options:

- **Pure-Rust `candle` Whisper** (`candle-transformers`, MIT OR Apache-2.0): no C++ build, but no
  word timestamps out of the box (we would write cross-attention DTW ourselves), slower CPU
  inference than ggml's tuned kernels, and a large new dependency tree in a core area.
- **whisper.cpp command-line binary as a sidecar process** (prebuilt `whisper-bin-x64.zip`):
  no compile step and crash isolation, but a third-party executable in the installer whose CPU
  baseline we do not control, text/JSON parsing of its output, and a second pin to maintain like
  FFmpeg. Kept as the fallback if `whisper-rs` cannot be built on `windows-latest`.
- **GPU (Vulkan or CUDA) builds:** Vulkan needs the Vulkan SDK (headers, `glslc`) on every build
  machine and in CI; CUDA needs the CUDA toolkit and NVIDIA-only runtime DLLs (licence and size).
  CPU-only meets the budget for a hobby editor; a `vulkan` cargo feature can be revisited by a new
  ADR if transcription time becomes a problem.
- **ONNX Runtime models (`ort`, sherpa-onnx):** a large native runtime DLL (tens of MB) and model
  conversion; nothing gained over whisper.cpp for this use.
- **Vosk / Kaldi:** small and fast, but much weaker Polish accuracy and no punctuation, which caption
  segmentation needs.
- **Windows speech recognition APIs:** Polish dictation quality and offline availability depend on
  installed language packs; no word timestamps through WinRT.
- **Cloud recognisers:** not offline, need accounts and keys; against the local-first, free scope.
- **Bundling a model in the installer:** +264-574 MB for every user and every update.
- **`medium` q5_0 (539 MB):** about the size of turbo q5_0 but slower (24 decoder layers) and not
  better on Polish than large-v3-turbo.

## Consequences and risks

- New crates: `whisper-rs` 0.16 and `whisper-rs-sys` (Unlicense, in `deny.toml`'s allow list),
  `sha2` 0.10 (MIT OR Apache-2.0, already in `Cargo.lock`), `reqwest` 0.13 as a direct dependency
  of `src-tauri` (already in the tree). whisper.cpp/ggml (MIT, C/C++ inside `whisper-rs-sys`) is
  invisible to cargo-deny: its licence is added to the generated third-party licence list by hand
  (`scripts/gen-licenses.mjs` extra entry). Model weights (OpenAI Whisper, MIT) are downloaded by
  the user, not distributed by us; the About page credits them.
- Build: CMake must be on `PATH` (or `CMAKE` set) on the dev machine; the setup script checks it.
  A cold build compiles whisper.cpp once (a few minutes); incremental builds do not. The release
  exe grows by a few MB.
- The first transcription downloads 264-574 MB; a bad network shows a resumable error.
- Pre-AVX2 CPUs cannot transcribe (clear `unavailable` error); everything else in the app works.
- Whisper can hallucinate text on silence or music; the 60-minute cap, muted music tracks and the
  caption editor are the mitigations. Word timings are approximate (decision 6).
- RAM: about 1 GB while `accurate` runs.
