# Task 1008: MCP — stabilise, auto reframe and smooth slow motion

**Tier:** 3 · **Agents:** `architect`, `backend` · **Depends on:** `0770`, `0780`, `0920`, all done
**Coordinate with:** `1005` (auto colour correction, `auto_adjust`, is its phase B; tracked regions its phase E)
**Spec:** `docs/design/mcp-server.md`, `docs/design/motion-analysis.md`, `docs/design/retime-image-processing.md`, `docs/feature-catalog.md` (`F3.34`–`F3.37`, `F3.40`, `F3.42`), `AGENTS.md`

## Why

A client had to work out every 9:16 framing by hand (recipe 5 even tells it to use scale 3.16) and could
not steady a shaky clip or make slow motion smooth (reported 2026-12-31). The inspector does all three.

## Scope

- **architect:** schemas in `mcp-server.md`; take stabilisation, reframe, frame blending and fit mode out
  of "Not covered".
- **`stabilize_clip`:** level off, light, medium or strong. The first use analyses the clip in a job
  (`start_stabilization`), later changes are immediate (`set_stabilization`).
- **`auto_reframe`:** clips and an optional tracked region (`start_auto_reframe`); answers which clips had
  no subject and stay centred. The description says to call `set_project_format` first.
- **Fill the frame without a subject:** `fit` (`PropertyValue::Fit`) in `set_clip_property`, so that a clip
  fills a 9:16 canvas without arithmetic; flip in the same place, since it is the same mapping.
- **Smooth slow motion:** `frameInterpolation` (none, blend, smooth) next to the speed in `set_clip_speed`,
  and in `set_clip_property` together with motion blur and picture noise reduction.
- `get_project_summary` reports stabilisation, reframe, fit, flip, interpolation, blur and denoise when set.
- Jobs follow the convention of `1004` / `1005`. Handler tests for photos, text and locked tracks, a missing
  GPU and cancelling. Recipe 5 uses `auto_reframe` instead of the scale by hand.

## Non-goals

- Colour correction and object tracking (`1005`); masks, blend modes, chroma key.

## Done when

- a client turns a 16:9 talking head into 9:16 with the face in the picture and no numbers of its own
- it steadies a shaky clip and slows one to 40 % with smooth frames; preview and export agree
- each is undoable and visible in the summary; `mcp-server.md`, `mcp-recipes.md` and the catalog notes are
  updated; `pnpm check` passes
