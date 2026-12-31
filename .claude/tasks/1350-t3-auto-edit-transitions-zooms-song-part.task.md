# Task 1350: Auto edit — transitions, zooms and the best part of the song

**Tier:** 3 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `0970`, `0550`, `0580`, `0740`, all done
**Coordinate with:** `1004` (Auto edit over MCP: the new options belong in its tools)
**Spec:** `docs/design/auto-highlights-edit.md` (§1 non-goals, §6), `docs/design/beats.md`, `docs/feature-catalog.md` (`F4.13a`), `AGENTS.md`

## Why

*Auto edit* cuts the selected media to the beat with hard cuts only, and always starts at the song's first
beat. `0970` left zooms, transitions and choosing the part of the song out on purpose; the owner now wants
them (2026-12-31). For a 15 or 30 s Short the first bars are often a quiet intro.

## Features

- [ ] `F4.13a` Auto edit options: transitions, zooms, part of the song

## Scope

### Architect first

Update `auto-highlights-edit.md`: move the three items from the non-goals to decisions. The plan stays
deterministic, and the result ordinary clips in one undo step.

- **Part of the song.** Suggest a start for the asked length from what the analysis already has (onsets,
  beats, level): a loud, steady part that starts on a beat, best at the start of a bar or after a rise.
  *Best part* (default when the song is longer than the edit), *From the start*, or a start the user picks on
  the waveform. Fade in when it does not start at the beginning of the song.
- **Transitions.** Off, *A few* (default) or *Many*, from a small set that suits music cuts (cross dissolve,
  flash, whip pan, zoom). On strong beats and changes of scene or file, never on every cut; short enough for
  the segment and inside the scene, so that no other shot flashes up in the handles.
- **Zooms.** Off or *Gentle*: a slow move in or out per photo and long shot, from existing clip animations or
  scale keyframes, centred on the face when one was found. No black edges, no zoom on every segment.
- Defaults must look good on real phone footage; compare the variants before fixing the numbers.

### Backend

- `AutoEditSettings` and `AutoEditPlan` gain the options and what was chosen; `plan_auto_edit` stays pure and
  fast; `build_auto_edit` adds the music's source start, transitions and zooms to the same command.
- Property tests: cuts stay within half a frame of the beat with every song start, transitions fit, the same
  input gives the same plan. Old behaviour with everything off.

### Frontend

- Three controls in `AutoEditView`, the chosen part of the song with a play button, transition marks in the
  storyboard, EN/PL strings.

## Non-goals

- Speed ramps, titles, effects per beat, choosing songs, any model or download.

## Done when

- with real phone clips and a two-minute song, a 30 s edit starts at a lively part, has a few fitting
  transitions and gentle zooms, and the cuts are still on the beat; one undo removes it
- each option can be turned off, and all off gives the edit of `0970`
- app-core tests, Vitest, e2e `38-auto-highlights-edit` and `pnpm check` pass; bindings regenerated; `F4.13a`
  updated in the catalog
