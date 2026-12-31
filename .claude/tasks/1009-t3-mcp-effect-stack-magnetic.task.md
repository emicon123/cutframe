# Task 1009: MCP — remove, reorder and change effects; magnetic timeline

**Tier:** 3 · **Agents:** `backend` · **Depends on:** `0570`, `0920`, both done
**Spec:** `docs/design/mcp-server.md`, `docs/design/effects.md` §4, `docs/design/timeline-editing.md`, `AGENTS.md`

## Why

An AI client can add an effect with `apply_effect` but not take it off, change its order or switch it off;
`undo` is the only way back and also removes later work. It sees `magnetic` in `get_project_summary` but
cannot change it (reported 2026-12-31). Every command exists. Small task; a good first one of the MCP group.

## Scope

- `get_project_summary`: each effect gets its `effectInstanceId` (missing today) and the list is in the
  order of rendering, said in the description.
- `remove_effect` (`RemoveEffects`; one or several instances), `move_effect` (`MoveEffect`, new index),
  `update_effect` for the parameters, `mix` and `enabled` of an instance (`SetEffectParam`,
  `SetEffectEnabled`) and a reset (`ResetEffect`). Parameters are checked as in `apply_effect`. A parameter
  with keyframes needs a time or an explicit clear, as `set_clip_property` does.
- `apply_effect` answers with the new instance ids, and says when it replaced an instance (one filter and one
  adjustment set per clip).
- Effects that the app keeps in a fixed place (`leading_before`, cutout) cannot be moved out of it: a clear
  error or the clamped index in the answer.
- `set_magnetic` (`SetMagnetic`), with a description of what the magnetic main track does to `move_clip`,
  `delete_clip` and `add_clip`.
- One undo step per call, nothing in the history for a call that changes nothing.

## Done when

- a client adds three effects, reorders them, changes a parameter, switches one off and removes one, and
  the summary and `capture_frame_at` follow each step; undo goes back one step at a time
- it turns the magnetic timeline off, leaves a gap on the main track and turns it on again
- handler tests, the catalog/dispatch test and `pnpm check` pass; `mcp-server.md` lists the tools
