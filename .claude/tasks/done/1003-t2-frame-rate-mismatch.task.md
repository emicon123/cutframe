# Task 1003: Warn about or match a project frame rate that differs from the footage

**Tier:** 2 · **Agents:** `architect` (short note), `backend`, `frontend` · **Depends on:** `0100` (project settings, done)
**Spec:** `docs/feature-catalog.md` (`F0.18a`), `docs/design/project-lifecycle.md`, `docs/design/mcp-server.md`, `AGENTS.md`

## Why

25 fps footage in a 30 fps project repeats every fifth frame, which shows as judder in pans. Nothing
says so today: a project keeps its rate whatever is added, the user has to know about it and open
*Project settings*. An AI client made this mistake too (2026-12-31): it left 30 fps with a 25 fps source.
The rate of each media is known (`MediaInfo` frame rate, `list_media.frameRate`).

## Features

- [x] `F0.18a` Frame rate of the project follows the first footage; a warning when they differ later

## Scope

Recommended behaviour; the architect settles the details in `project-lifecycle.md`:

- **Match automatically** when the first video goes onto an empty timeline and the user has not chosen a
  frame rate for this project: the settings change and the clip are one undo step, and a toast says
  which rate was taken. Only the frame rate, never the canvas size.
- **Warn** in every other case: a quiet notice, once per project and rate, when a video with another
  rate is added, with *Use 25 fps* and *Keep 30 fps*. The same line in the *Project settings* dialog
  and before an export while most of the footage on the timeline has another rate.
- **What counts as different:** 29.97 against 30 and 23.976 against 24 do not warn; 50 in 25 and 60 in
  30 (whole multiples) do not warn; variable frame rate phone footage uses its nominal rate, rounded
  to a common one; slow-motion footage (above 60 fps), photos, stickers and audio are ignored. Clips
  whose speed was changed do not count.
- **backend:** a pure function in `app-core` that gives the dominant rate of the footage and whether it
  matches (unit tests with mixed rates, VFR, multiples); settings change through the existing
  `SetProjectSettings`. If "chosen by the user" must be stored, add it with a schema migration.
- **MCP:** `add_clip`, `get_project_summary` and `export_video` answer with a `frameRateWarning` in words
  that names `set_project_format`; the automatic match works for `add_clip` too and is reported.
  `set_project_format` takes every rate the dialog offers; today only 24, 25, 30 and 60, so not 23.976 or 29.97.
- **frontend:** toast and notice with EN/PL strings; they must not cover the native preview.

## Non-goals

- Converting footage, or different frame rates within one timeline.
- Smooth interpolation between rates (*Between frames → Smooth* exists for slow motion).

## Done when

- 25 fps footage in a new project gives a 25 fps project, and one undo takes both back
- the same footage in a 30 fps project with clips warns once; *Use 25 fps* moves no clip and is undoable
- an MCP client gets the warning in the answer of `add_clip` and in the summary
- app-core tests, Vitest, a Playwright spec and `pnpm check` pass; bindings regenerated after IPC changes;
  `F0.18a` updated in the catalog
