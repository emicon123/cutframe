# Task 1200: Social platform export profiles, checks and preview guides

**Tier:** 2 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `0390` (export video), `0560` (canvas presets, guides), `0650` (export extended)
**Coordinate with:** `1210` (export queue reuses the profile table), `1220` (social details in the export dialog), `1000` (MCP `export_video` names if profiles are exposed there)
**Spec:** `docs/feature-catalog.md` (`F2.70`, `F2.71`, `F2.104`, `F2.113`), `docs/design/export.md`, `docs/design/export-extended.md`, `docs/design/project-lifecycle.md`, `AGENTS.md`

## Why

Cutframe targets YouTube and Shorts first: the export dialog has YouTube 1080p / 4K, Shorts
and Square presets, the export checks warn only about YouTube Shorts rules, and the preview has one
generic short-video app overlay. Somebody making TikToks, Instagram Reels or 4:5 feed posts has to
guess which canvas, resolution, fps and bitrate to pick, and gets no warning when the canvas is 16:9.
Give them platform profiles, honest advisory checks and platform-specific safe-area guides — local
data and UI only, no upload, account or licensed asset.

## Features

- [ ] `F2.113` Social platform export profiles: TikTok, Instagram Reels, Instagram Feed (4:5),
  YouTube Shorts, Facebook Reels — resolve to existing export fields for the current canvas and warn
  (never block) when aspect, duration, fps or estimated size disagrees with the profile.
- [ ] `F2.70` Project settings: platform-named short-form canvas presets (9:16 1080×1920 for
  TikTok/Reels/Shorts, 4:5 1080×1350 for Instagram feed) beside the existing aspect presets.
- [ ] `F2.71` Preview guides: platform-specific overlays for TikTok, Instagram Reels and YouTube
  Shorts (safe areas / UI mock), beside the existing generic short-video app guide; preview only,
  never exported.

## Scope

### Architect first

Add a short design section (or `docs/design/social-export.md`, linked from the export docs):

- One versioned data table of platform recommendations and limits (aspect, resolution, fps,
  recommended quality/bitrate, duration, file size) with a verified-on date and source per entry.
  Warnings are advisory; no new blocking rule beyond existing format validation.
- How a profile maps to `VideoExportSettings` without touching the render/export pipeline: the
  output aspect always stays the project canvas aspect. A profile whose aspect does not match the
  canvas is shown as unavailable or as a warning that names the matching Project settings preset;
  changing the canvas is a normal undoable project edit and is never done silently by picking an
  export profile.
- Canvas presets and default export preset selection by canvas (today in
  `ui/src/features/export/presets.ts` and `ui/src/features/project/settings.ts`).
- Platform guide geometry per canvas aspect in the shared overlay (`CanvasGuideState`,
  `crates/engine/src/render/overlay/extras.rs`, `ui/src/features/preview/previewStore.ts` and
  `overlaySync.ts`): one platform selected or the existing generic `socialUi`; stored in
  `localStorage`; drawn in preview only, never in export.

### Backend

- Extend the preview overlay state and IPC for the platform guides; keep the existing
  `safeAreas`, `thirds`, `center` and generic `socialUi` behaviour; tests and overlay/golden checks.
- No export encoder, FFmpeg filter or licence change: profiles use the existing H.264/HEVC + AAC MP4
  export path.
- If profiles are exposed to MCP `export_video` (coordinate with `1000`), use one shared enum/table
  instead of duplicate hard-coded names.

### Frontend

- Project settings: platform-labelled canvas presets. Export dialog: a Platform/Profile select (or
  grouped preset list) with TikTok, Instagram Reels, Instagram Feed 4:5, YouTube Shorts and Facebook
  Reels, keeping YouTube 1080p / 4K / Shorts / Square and saved user presets working; picking a
  profile fills resolution, fps and quality, never range, cover, folder or file name.
- Export summary checks: aspect/canvas mismatch, duration over the platform limit, estimated size
  over the limit, fps outside the profile range and a bitrate/quality hint — warning tone like
  `shortsNotVertical` / `shortsTooLong`, not blockers. The platform name and advice are localised
  EN/PL.
- Preview guides menu: TikTok, Instagram Reels and YouTube Shorts entries, mutually exclusive with
  each other and with the generic social UI guide; remembered in `localStorage`.
- Vitest for profile mapping, checks and guide state; update the e2e export/guides specs if they
  cover these flows; Polish strings in `ui/src/i18n/pl.ts` in the same change.

## Non-goals

- No TikTok/Instagram/YouTube API, upload, OAuth, accounts or cloud; no automatic posting.
- No asset, music, sticker or trend library and no paid/licensed content.
- No output aspect different from the canvas (letterboxing/cropping is the render plan's existing
  fit mode; reframing stays an editing task, 0770).
- No platform limits without a source/date; the table must be easy to update when a platform
  changes its rules.

## Done when

- A new 9:16 project offers TikTok, Instagram Reels, YouTube Shorts and Facebook Reels; a 4:5
  project offers Instagram Feed 4:5; a 16:9 project explains which canvas is needed instead of
  silently producing a wrong format.
- Picking a profile fills the export fields, the summary shows the right warnings (e.g. a 4-minute
  TikTok export, an oversized estimate) without blocking export; existing presets and saved user
  presets round-trip.
- Preview shows distinct TikTok, Instagram Reels and YouTube Shorts guides (checked in `pnpm dev`),
  never in export; the generic guide still works.
- Manual check on Windows with a real phone clip; Vitest and overlay tests added; e2e updated where
  covered.
- `pnpm check` passes; after IPC changes `pnpm bindings` is re-run and `ui/src/bindings.ts`
  committed; catalog rows F2.70 / F2.71 / F2.113 updated with evidence; PL/EN complete.
- Architecture rules in `AGENTS.md` hold (no frames over JSON IPC, no new external dependency
  without justification, imported assets stay local).
