# Task 0495: Fix the findings of the 2026-12-03 manual test pass

**Tier:** fix · **Agents:** `backend`, `frontend` (architect only for item 3 if the IPC changes)
**Spec:** `docs/design/text.md` §layout (font query), `docs/design/export-extended.md` (range, "After F2.97 lands"),
`docs/design/timeline-productivity.md` (F2.97), `docs/design/captions*.md`, `CLAUDE.md`

## Why

An AI-driven manual test of every done task (2026-12-03, branch `claude/project-thread-gkhilo`) found these
bugs. The user asked for all of them to be fixed. The ruler-seek frame-grid bug was already fixed in that run.

## Fixes

1. **Bold on a font with no bold face falls back to another family.** With an imported Pacifico (Regular
   only), Bold renders the text in a different font (looks like the default); Italic alone works (synthetic
   skew). `docs/design/text.md` says: fontdb query with the nearest weight, swash embolden when the face is
   lighter than a requested weight >= 600. Likely in `crates/engine/src/text/layout.rs`: cosmic-text matches
   `Attrs::weight(700)` against other families before the requested one. Resolve the face weight inside the
   requested family first (e.g. query the library for the nearest weight and pass that weight to `Attrs`,
   keeping `embolden` driven by the requested weight). Test: a golden or layout test with a regular-only face
   and `weight: 700` keeps the family and sets `embolden > 0`.
2. **Export range "In to out" is missing.** `export-extended.md` ("After F2.97 lands (0630)") says the
   Range select gains *In to out*, default when the timeline has in/out points, filled from them; no IPC
   change. Today the range is only *Whole timeline* / *Custom* (custom starts at the playhead), and `I`/`O`
   marks (`timelineViewStore.range`) are ignored by the dialog. A one-sided mark (only I or only O) should
   use the timeline start/end for the other side. Vitest for the default choice and the filled values.
3. **Default names are English in the Polish UI.** "Untitled project" (`src-tauri/src/ipc/commands.rs`
   `DEFAULT_PROJECT_NAME`) and track names "Video 1", "Audio 1", "Text 1", "Captions 1"
   (`app_core::Project::next_track_name`). Pick one approach and note it in the design: either the UI sends
   localized default names with the commands that create projects/tracks, or the UI displays a localized
   name for untouched defaults. The stored name must stay stable for saved projects. Every new string gets
   its Polish translation.
4. **Small ones**
   - A failed import is not written to the log file (F0.09): the toast shows the error but
     `logs/cutframe.*.log` has no line for it. Log it (warn) with the file name and reason.
   - `corrupt-head.mp4` (a file with a damaged header, in `%CUTFRAME_TEST_MEDIA%`-extra set
     `D:\cutframe-testmedia-extra\`) is accepted as online media. Decide on a probe that rejects it (e.g.
     decode the first frame at import) or mark it as damaged; F1.13.
   - SRT export: consecutive cues overlap by 1 ms (`00:00:04,534` end, then `00:00:04,533` start) because
     ends and starts are rounded differently. Round both edges the same way so a cue never starts before
     the previous one ends.

## Done when

- every fix above works end-to-end (`pnpm e2e` with `CUTFRAME_TEST_MEDIA` set, plus `pnpm dev` checks)
  and has tests (Rust unit/golden tests, Vitest)
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `CLAUDE.md` hold

## Outcome (2026-12-10)

1. `FontLibrary::nearest_weight` picks the weight the requested family has; layout asks the shaper
   for it, so a regular-only family asked for bold keeps its face and is emboldened (before, cosmic-text
   matched a bold face of another family, e.g. Segoe UI on Windows).
2. The export dialog offers *In to out* when the timeline has an in or out mark and opens on it
   (`inOutRange`); a one-sided mark uses the timeline start or end.
3. Stored default names stay English; `ui/src/lib/defaultNames.ts` shows them translated
   (`t.defaultNames`): top bar, window title, inspector, unsaved prompt, Save As / export names,
   track headers. Noted in `docs/architecture/08-ui-architecture.md` §9.
4. Each refused import file is logged (warn) with its path, kind and detail; the probe rejects an
   MP4/MOV whose last index entry starts past the end of the file (`corrupt-head.mp4`, cut-short
   copies of a fixture); SRT edges both round to the nearest millisecond, so touching cues stay touching.

Checks: `pnpm check`, `pnpm e2e` with `CUTFRAME_TEST_MEDIA` (14 passed).
