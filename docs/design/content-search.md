# Design: search media by content

- **Status:** Implemented (task 0960)
- **Date:** 2026-12-29
- **Feature:** F4.22
- **Decision record:** ADR-0017 (model, runtime, index). Download rules: ADR-0011 §4.
- **Builds on:** `media-import.md` (preview cache), `platform-integration.md` (jobs)

## 1. Goal

Type "rower" or "people at a table" and get the moments of the imported videos and photos that show it, in Polish or
English, with nothing leaving the computer. Or pick a found moment and get pictures that look like it.

**Non-goals:** searching the timeline, spoken words (that is captions), recognising particular people, tags.

## 2. Overview

```mermaid
flowchart LR
  M[Videos and photos] -->|a picture every 2 s| J[content-index job]
  J -->|picture model| I[(content-v1.bin per media)]
  Q[Description] -->|text model| E[Embedding]
  P[Picked moment] --> E
  I --> R[best_moments]
  E --> R --> L[Media, time range, best picture]
```

## 3. Model (`vision::semantic`)

`ImageEncoder` takes a 256 x 256 RGB picture (squeezed, as in training; values to -1..1). `TextEncoder` takes a text:
lower case, single spaces, Gemma word pieces, an end mark, filled up to 64. Both give a vector of 768 numbers with
length 1. The tokenizer was compared with the reference on 4090 texts in several languages: no difference.

## 4. Index

- **Sampling** (`engine::media::analysis::sampled_frames`): every 2 s, at most 1800 times, evenly over longer videos. A
  key frame within half a step is taken instead of decoding up to the exact time. A photo is one picture. Colours are
  converted for the display (HDR is tone-mapped) and the picture is upright.
- **Pictures that did not change** (mean difference of 3 of 255 or less) are not embedded again; the one before stands on.
- **File** `content-v1.bin` in the media's preview cache folder: end, points visited and planned, then a time and 768
  16-bit numbers per picture (1.5 KB). An hour of video is at most 2.8 MB.
- **Key: the content hash.** The index therefore survives reopening and moving or relinking the file, and is shared by
  projects. A file that changed has another hash after relinking, so it is looked through again. Clearing the cache
  removes it; the next search mode visit makes it again.

## 5. Search

The query vector is compared with every picture. Kept are pictures above a floor and above a part of the best score
(`MomentLimits`); kept pictures in a row are one moment, which reaches as far as scores stay at 85 % of its best picture.
At most 60, best first.

| | Floor | Part of the best | Why |
|---|---|---|---|
| Description | 0.06 | 0.75 | right answers score 0.08 to 0.15, unrelated ones about 0 to 0.05 |
| Picture | 0.65 | 0.75 | unrelated pictures already score about 0.5 |

## 6. Job and IPC (`src-tauri/src/content_search.rs`)

One job at a time (`JobKind::contentIndex`), on its own thread below normal priority. It pauses for playback, edits and
export. It works on the open project and takes in media added meanwhile. After a cancel, a crash or a quit the
finished media, and the finished part of a cancelled one, need no new run. Unreadable media is skipped for the session;
missing media waits until it is back.

Commands and events: `05-ipc-contract.md` §4.6d-4. Missing or changed media is counted as `skipped`; its old index, if
there is one, can still be searched.

## 7. User interface

*Content* beside the search box of the media panel switches what the box looks at (`uiStore.mediaSearch`); name search is
unchanged and always there.

- **No model:** what it does, the size and *Download*. Nothing is downloaded before that.
- **Indexing starts by itself** while the mode is open, once per set of media: after a cancel or a failure it waits for
  *Continue* or for new media. A line at the bottom shows how far it is; results come in while it runs.
- **Results:** the filmstrip picture of the best moment, the file name and the time range. A click plays the media in the
  source preview at that picture. *Find similar pictures* searches for that picture.
- The menu in the bottom line deletes the model. The indexes stay.

State and actions are in `features/media-bin/contentSearch.ts`, the panel in `ContentResults.tsx`.

## 8. Tests

- `vision`: tokenizer rules, index file, moments and limits. Ignored, with the real model: `tests/semantic_models.rs`.
- `engine`: `sampled_frames` (times, key frames, resuming, cancel).
- `src-tauri`: job, resume, relink, deletion and search with made-up encoders, download with a local server. Ignored, with
  the real model and your own videos: `real_media_is_searched` (its comment says how to run it).
- `ui`: `ContentResults.test.tsx`. e2e: `35-content-search` (up to the download offer; CI does not download the model).

## 9. Measured

Three made-up 45 s videos of nine photos each, on four cloud CPU cores: 20 to 24 s to look through all, 0.2 s per search
(2 s for the first). "bicycle", "rower" and "na rowerze" each gave exactly the two shots with a bicycle, in the first two
places; "słoń", "koń", "miś" and "laptop" the right one. "wulkan", which nothing showed, gave a snowy mountain.

## 10. Limits

- A shot shorter than 2 s can fall between two samples. Small things in a wide shot are often missed.
- Names of people and places, text in the picture and counting are hit and miss.
