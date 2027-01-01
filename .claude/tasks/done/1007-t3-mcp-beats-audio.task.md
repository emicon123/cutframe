# Task 1007: MCP — beats, loudness, noise reduction, ducking and mixer

**Tier:** 3 · **Agents:** `architect`, `backend` · **Depends on:** `0611`, `0730`, `0740`, `0920`, all done
**Coordinate with:** `1004`, `1005` (job results and `cancel_job` are shared)
**Spec:** `docs/design/mcp-server.md`, `docs/design/beats.md`, `docs/design/pro-audio.md`, `docs/design/audio-polish.md`, `docs/feature-catalog.md` (`F3.13`–`F3.21`, `F3.24`), `AGENTS.md`

## Why

Over MCP the sound of a project is volume, fades and speed. A client cannot hear, so it cuts to music by
guessing and cannot check a mix. The app measures all of this already: beats, loudness, noise. Each
item has a tested command or job; the work is argument mapping, job results and tests.

## Scope

### Architect first

Tool names and schemas in `mcp-server.md`; take beats, denoise and ducking out of "Not covered". Prefer a few
tools with optional fields over one tool per slider.

### A. Beats

- `detect_beats` for a clip (`start_beat_detection`): answers with the beat times on the timeline and the
  tempo, or that there is no steady beat. `list_markers` holds project markers only, so the beats of a clip
  need a read of their own (in the answer, and again later without a new analysis). `clear_beats`.
- `cut_to_beats` with mode (shorten or split), every 1 to 16 beats and the first beat; answers with the
  report (cuts, clips too short).

### B. Loudness

- `measure_loudness` of the timeline: integrated LUFS and true peak, as the mixer shows them.
- `normalize_loudness` of the timeline or of listed clips to -14 (default), -16 or -23 LUFS.

### C. Clean-up and mix

- `reduce_noise` for clips with a strength (`ReduceNoise` learns the noise in a job), and voice enhancement
  (`PropertyValue::Enhance`).
- `set_track_audio`: track volume, pan, equaliser and compressor presets, and ducking (which track goes down
  under speech, amount, threshold, attack, release; tracks that are left out). `set_master_audio`: master
  volume and limiter.
- `get_project_summary` reports the settings that differ from the default, per track and for the master.

### Cross-cutting

- One undo step per call; jobs follow the convention of `1004` / `1005`; no sound device is needed.
- Handler tests for ranges, clips without sound, no beat found, a cancelled job; one step in
  `e2e/specs/36-mcp-edit.spec.ts`. Recipes: cut to the beat of a song; voice over music at -14 LUFS.

## Non-goals

- Recording, text to speech, voice effects, solo, sending audio to the client.
- Choosing a part of the song: `1350`.

## Done when

- a client cuts clips to `audio-song-44k-stereo-2min.mp3` and the cuts are within a frame of the beats
- it lowers music under a voice-over, brings the video to -14 LUFS and confirms both by reading them back
- each edit is one undo step; `mcp-server.md`, `mcp-recipes.md` and the catalog notes are updated;
  `pnpm check` passes
