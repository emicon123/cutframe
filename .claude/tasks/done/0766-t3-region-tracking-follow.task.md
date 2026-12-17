# Task 0766: Track any object; let a blur, an effect, a title or a sticker follow it

**Tier:** 3 · **Agents:** `backend`, then `frontend` · **Depends on:** 0765 (done, v0.8.4)
**Spec:** `docs/design/region-tracking.md` (the design: read it fully), ADR-0013 (amendment
2026-12-16), ADR-0002 (schema v15), `docs/design/face-tracking.md` (phase 1 code it reuses),
`docs/design/preview-manipulation.md` (overlay, pointer), `docs/feature-catalog.md` (`F3.38`,
`F3.39`, `F2.42`), `AGENTS.md`

## Why

Phase 2 of face tracking, asked for by the owner on 2026-12-16: track any object (number plates,
a person, a ball) from a box drawn on the preview, and attach other things to the track: a
`privacy-blur`, any clip effect with a centre point, or another clip (title, sticker, shape,
picture-in-picture). Takes `F3.38` and the "plates / any region" part of `F3.39` out of `0770`.

## Scope

- **Must:** Track object (box drawn on the paused preview, engine-drawn, tracking starts on
  release, both directions over the clip, background job with progress/cancel); tracked objects
  stored in the project per media (schema v15) with rename/delete; Blur a tracked object;
  Follow with an effect of the clip (point, plus size for `privacy-blur`/`mask`); Follow with
  another clip (baked position keys, offset from the playhead); all undoable, one entry each.
- **Optional (cut first):** design step B6/F5 "Find faces" (store phase-1 face tracks as tracked
  objects without blurring); the design's cut list in §11 if scope must shrink further.
- **Out:** follower scaling/rotation, extending or merging tracks, MCP tools (0920), tracking on
  photos/freeze/text/shape/compound clips, live follow links.

## Steps (design §11)

backend: B1 placement move to `app_core::placement` (refactor alone, goldens unchanged) → B2 model
+ schema v15 → B3 commands → B4 `vision::region` tracker + `analysis_frames_backward` → B5 shell
job, commands, event, views, engine overlay, `pnpm bindings`, architecture docs → (B6 optional).
frontend (after B5): F1 store + draw mode → F2 Tracked objects section → F3 Follow (row + effect
menu) → F4 e2e `18-object-tracking.spec.ts` → (F5 optional).

## Done when

- on real footage a title follows a walking person across a 10-second clip without manual fixes,
  and a tracked number plate (or any object) stays blurred, in preview and export (manual check in
  `pnpm dev` + exported file, noted in the catalogue)
- `app-core` unit + property tests (placement, thinning, follow keyframes, commands, migration),
  `vision` tracker tests (synthetic + `face-pan-2s.mkv` + ignored timing), `engine` backward
  analysis + overlay tests with goldens unchanged, `src-tauri` job tests, Vitest for the UI logic
- `pnpm e2e` passes including `18-object-tracking.spec.ts` (on this PC:
  `CUTFRAME_E2E_CDP_PORT=9333`), the real-clip case run with `CUTFRAME_TEST_MEDIA` set
- `docs/architecture/` updated (02, 04, 05, 06, 07); `F3.38` and `F3.39`/`F2.42` notes updated in
  `docs/feature-catalog.md`; `0770` keeps only F3.34, F3.40, F3.41
- `pnpm check` passes; `pnpm bindings` re-run after IPC changes; every new UI string has Polish
- architecture rules hold (undoable commands, no frames or samples over JSON IPC, i64 flicks,
  one render graph, LGPL-only)
