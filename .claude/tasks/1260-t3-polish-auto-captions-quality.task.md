# Task 1260: Polish auto captions — measured quality and tuning

**Tier:** 3 · **Agents:** `backend` · **Depends on:** `0710` (auto captions)
**Coordinate with:** `1010` (translated captions consume caption/word times), `0720` (speech tools)
**Spec:** `docs/feature-catalog.md` (`F3.01`), `docs/design/captions.md`, ADR-0011, `docs/design/speech-tools.md`, `AGENTS.md`

## Why

Auto captions exist: local whisper.cpp (`large-v3-turbo q5_0` accurate, `small q8_0` fast), model
download after consent, DTW word times, one undo step. But F3.01 stays `partial` because **Polish
quality, word-level timing and 5-minute speed were never measured** — tests used synthetic speech.
Polish is the owner's language and captions are one of the main short-form features, so measure on
real Polish speech, tune what clearly underperforms, and record the numbers. Models are already
local and permissively licensed; no paid service or cloud.

## Features

- [ ] `F3.01` Auto captions — close the open measurement: real Polish speech WER/CER, word/segment
  timing accuracy and 5-minute throughput for both models; tune if needed; update the catalog row
  to `done` or state the remaining gaps honestly.

## Scope

### Backend

- **Fixture outside the repo:** a small real Polish speech set at
  `%CUTFRAME_TEST_MEDIA%\speech\pl\` (owner-recorded or CC0/CC-BY material with a licence/attribution
  README beside it; never commit media). Include at least: clean speech, one phone/noisy recording,
  two speakers if available, one 5-minute file for speed, and a reference transcript; document how
  to obtain/record it so the ignored tests skip with a reason when the folder is absent.
- **Benchmark:** add ignored Rust tests/tooling (likely in `crates/speech` / `src-tauri`) that run
  both shipped models with `pl` (and check auto-detect) and report WER/CER, word time deviation,
  segment boundaries, total time and real-time factor; write the measured table and date into
  `docs/design/captions.md` (with CPU used, model names, fixture description).
- **Evaluate and tune** based on measurements:
  - language handling/default and prompt/punctuation for Polish (diacritics, capitalisation,
    sentence punctuation, short words like „nie”/„się”);
  - caption line splitting and word-time alignment used for karaoke highlight/split/merge, including
    whether Polish punctuation/long words break lines awkwardly;
  - 5-minute speed and memory: chunking/VAD/decoding settings, progress/cancel responsiveness;
  - filler-word list already covers Polish (`0720`); verify against real speech if in scope, no new
    feature.
  Do not introduce a new model or paid service; if a model change looks necessary, it needs an ADR
  and permissive licence — prefer tuning the existing models first.
- **Tests:** unit tests for any splitting/timing helpers; ignored real-speech tests for the
  benchmark; CI stays offline and skips without the fixture; no model download in CI.

### Frontend

- Only if tuning changes Auto captions dialog defaults, presets, progress or warnings: keep PL/EN
  strings and `TranscriptionDialog` tests in step; otherwise no UI change.

## Non-goals

- No translated/bilingual captions (`1010`), no cloud transcription, no new speech model without
  ADR, no speaker diarization, no lyric recognition (`F3.08` is n/a).
- No committing real voice recordings or model binaries to the repository.

## Done when

- The fixture/README exists outside the repo (or the ignored tests skip with a clear reason) and the
  benchmark reports WER/CER, word timing and 5-minute speed for both models; numbers are recorded
  in `captions.md`.
- Any clear Polish caption defects found are fixed (or listed as known limits with evidence); manual
  check in `pnpm dev` on Windows with real Polish speech: captions are sensible, Polish diacritics
  and punctuation OK, karaoke highlight stays in sync, 5-minute clip finishes in an acceptable time
  (recorded).
- `pnpm check` passes; F3.01 row updated (status + evidence note naming the fixture/date/limits);
  no new paid service or non-permissive model; architecture rules in `AGENTS.md` hold.
