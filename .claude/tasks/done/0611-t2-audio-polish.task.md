# Task 0611: Audio polish after 0610 (limiter, loudness, channel modes, drift, record paused)

**Tier:** 2 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `0610`
**Spec:** `docs/design/audio-basics.md` ("Open questions" answered by the user on 2026-12-21), `CLAUDE.md`

## Why

The user answered the open questions of `audio-basics.md` (2026-12-21): do the limiter and recording
without playback as well as possible, keep B per-tap undo and the generated-audio folder as designed,
and assume they have one-channel microphone footage and long voiceovers.

## Scope

- **Master limiter (open question 4):** a true-peak brickwall limiter on the master, ceiling
  −1 dBTP, look-ahead, transparent release; same code in preview and export (shared mixer path),
  no allocation in the real-time path; on by default with a project or preference toggle per design.
- **Loudness meter (open question 4):** integrated / short-term LUFS (ITU-R BS.1770 / EBU R128 gating)
  and true peak, shown near the master meter while playing, plus a measurement of the whole
  timeline on export (or a "measure loudness" action) against the YouTube target −14 LUFS. No
  automatic normalisation unless the design argues for it.
- **Record without playback (open question 6):** the Voiceover panel can record at the playhead over
  a paused timeline; the take lands at the playhead.
- **Per-clip channel mode (open question 3):** stereo / left only / right only / mono (sum) on clips
  with sound, as a clip audio property with undo, applied in the mixer before pan.
- **Long-take drift correction (open question 5):** measure input vs output clock drift during a take
  and correct it so a 30+ minute voiceover stays in sync (resample the take or place it by the
  measured ratio); unit-tested.
- Open questions 1 and 2: keep as designed (B, one undo step per tap; files next to the project or in
  Music\Cutframe). Record the answers in the design.

## Done when

- every item works in `pnpm dev` paths and has tests (app-core commands, engine DSP tests: limiter
  never exceeds the ceiling on true-peak test signals, LUFS matches the EBU R128 reference signals
  within 0.1 LU, drift correction on a synthetic clock-skewed input)
- the feature catalog rows (F2.82, F2.83, F2.78 and any new rows) are updated
- `pnpm check` and `pnpm e2e` pass; `pnpm bindings` after IPC changes; Polish strings in `pl.ts`
