# Task 0775: Choose which faces to blur

**Tier:** 3 · **Agents:** `architect` (short design amendment), `backend`, `frontend` · **Depends on:** nothing (planned after `0770`; both threads checked there is no real dependency)
**Spec:** `docs/design/region-tracking.md` (§11 steps B6 and F5 "Find faces" are the starting point),
`docs/design/face-tracking.md`, ADR-0013, `docs/feature-catalog.md` (`F3.39`, `F2.42`), `AGENTS.md`

## Why

The owner asked (2026-12-25) for a way to blur only some of the faces in a clip. "Blur faces" (0765)
blurs every face it finds, at most the 8 largest. Today's workarounds are poor:

- run "Blur faces", then hide or remove the rows of the other faces: every row has the same name, so
  the user has to guess which row is which face
- "Track object" around one face, then Blur: the template tracker loses a face that turns away or is
  covered for more than about 0.5 s, and the blur then stays where the face was last seen

## Current state (checked on main, 2026-12-25)

- `src-tauri/src/face_blur.rs` detects, tracks, caps with `cap_tracks(MAX_TRACKS = 8)` and applies
  `AddFaceBlurs` in one job. Raw detections are cached per media (`faces-v1.json`).
- `TrackedRegionKind::Face` and the "Face {n}" / "Twarz {n}" names exist, but nothing creates such
  regions. Schema v15 already stores them, so no schema bump is expected.
- `AddTrackedRegion` adds one region per command; there is no batch version.
- `blur_tracked_region` always uses `KeyframeOptions::for_object`, which is wrong for faces: the pad is
  1.1 instead of 1.5 x 1.6 and the blur stays on after the face has left the picture.
- The preview overlay draws only one tracked box (the selected row's) and has no click target for it.

## Scope

- **Find faces:** a "Find faces" ("Znajdź twarze") button starts the existing analysis (progress,
  cancel, detection cache) and stores every face track found as a tracked region of kind `face`, as one
  undo step. Nothing is blurred yet. The cap of 8 does not apply here; the design sets a sane limit
  within `MAX_TRACKED_REGIONS` and the UI says when faces were left out. Running it again on the same
  clip does not add duplicates and keeps the user's names.
- **Choose:** the faces are listed with a thumbnail and a checkbox. On the paused preview each face
  visible at the playhead has a numbered box matching the list; clicking a box toggles the face, and
  chosen and unchosen boxes look different. Include select all / none. Boxes never appear in export.
- **Blur selected** ("Rozmyj zaznaczone"): one tracked `privacy-blur` per chosen face, with the row's
  mode and strength, all as one undo step. The other faces stay untouched. The cap of 8 applies to the
  chosen faces, with a clear message above it.
- **Face keyframes:** blurring a region of kind `face` uses `KeyframeOptions::for_rate`, also from the
  Blur button of a single row.
- **Recognisable rows:** a blur made from a tracked region shows whose it is ("Twarz 2") in the effect
  stack. If that needs a new project field, the design decides whether it is worth a schema bump.
- "Blur faces" stays as the one-click way to blur everyone.
- Works on the clips "Blur faces" accepts today: video, photo and freeze frame.
- **Out:** recognising that a face is the same person after more than 1 s out of the picture (needs a
  face embedding model and its own ADR; the returning face is a new entry to tick), the region tracker
  itself (`crates/vision/src/region.rs`), MCP tools (`0920`).

## Notes

- Start after `0770` is merged: it probably changes the same places (analysis jobs, IPC commands,
  preview overlay, inspector). Re-check "Current state" first and reuse what it adds.
- Thumbnails must not travel over JSON IPC; use the existing media protocol.
- When two faces cross, the tracker links boxes by position, so identities can swap. For a privacy
  feature this matters: test it, and warn or split the track if it cannot be made reliable.

## Done when

- on real footage with at least three people, choosing one face blurs only that face for as long as it
  is tracked, in preview and export, and the others stay sharp
- in a clip with more than 8 faces, a small face can be chosen and blurred
- undo removes one "Blur selected" as a whole; "Find faces" twice leaves no duplicates
- tests: `app-core` for the commands (batch add, blur several, face options), `src-tauri` job tests,
  `vision` test for two crossing faces, Vitest for the choice logic, and an e2e spec that finds faces,
  picks one and checks through the preview readback that only it is blurred
- `docs/architecture/`, the two design docs and the `F3.39` / `F2.42` rows of
  `docs/feature-catalog.md` are updated
- `pnpm check` passes; `pnpm bindings` re-run after IPC changes; every new UI string has Polish
- architecture rules hold (undoable commands, no frames over JSON IPC, i64 flicks, LGPL-only)

## Result (2026-12-25)

Done as designed in `region-tracking.md` §14. No schema bump: schema 22 had not been released, and the
only new field (`EffectInstance.region`) is optional. Where two faces meet both tracks are cut, so a
chosen face never turns into another person; the UI says that one person may then have several entries.

**Not manually tested:** real footage with three or more people, and a clip with more than 8 faces
(covered by job tests with fixed detections and by the e2e spec on a photo of three people).
