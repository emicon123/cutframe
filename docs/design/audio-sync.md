# Design: syncing clips by their sound

- **Status:** Implemented (task 0810). A record, not a spec.
- **Date:** 2026-12-27
- **Features:** F3.58 sync clips by audio waveform. Audited 2026-12-27, before the work: nothing existed.
- **Builds on:** `timeline-editing.md` §3.5 (links), §3.7 (bumping), `speech-tools.md` §4.2 (the 16 kHz
  mix), `beats.md` §6 (hearing a clip alone), `performance.md` §3 (jobs).
- **No ADR, no schema change, no new dependency:** the result is moved clips; `rustfft` was there.

## 1. Decisions

| Topic | Decision | Rejected (why) |
|---|---|---|
| What stays | Clips on the main track and on locked tracks; without any, the longest clip | Asking for a reference clip (one more step; the main track cannot have gaps anyway) |
| What is compared | Each clip as it plays (trims, speed), without volume, fades and effects | The source files (a match outside the used range helps nobody) |
| Several clips that stay | Every other clip goes to the one it matches best: two takes and two recordings sync in one go | One reference for all |
| Method | Loudness changes per band for a rough offset, then GCC-PHAT on the waves (§3) | Waves alone (fail between two microphones); a fingerprint library (dependency, coarser) |
| Position | Exact, not on the frame grid: clip times need not lie on it (`timeline-editing.md` §3.4) | Rounding to a frame (up to 17 ms of echo between the two microphones at 30 fps) |
| A recorder that ran first | Its beginning is cut at the timeline's start | Moving everything else to the right (the magnetic main track starts at 0) |
| No room on the track | The clip is bumped to a free or new track, as followers are | Failing with `overlap` |
| Linking afterwards | Not done; clips over the main track follow it already, and *Link* is one click away | Linking (the recorder would then be trimmed with the camera, unasked) |
| Drifting clocks | In sync in the middle of the overlap; the toast says how far off the ends are | Changing the speed of a clip (resampling, unasked) |

## 2. User flow

Select the camera's clip and the recorder's (Ctrl+click), then *Sync by audio* in the clip menu or the
Edit menu. It is enabled when two selected clips with sound are not linked to each other and one of them can move.
The job shows in the job list, where it can be cancelled. A toast says how many clips were synced, how
many have no sound in common with the others (they stay), whether a beginning was cut off, and from
30 ms on how far the devices' clocks drift apart. One undo step: `syncByAudio`.

**One long recording over several takes** is synced with one of them only. Split it between the takes
first; then every part finds its own.

## 3. Finding the offset (`engine::audio_sync`)

Every clip is mixed alone to 16 kHz mono and kept at 8 kHz, 16 bits (58 MB per hour).

1. **Coarse.** The level (log power) of 12 bands from 150 Hz to 3.8 kHz every 10 ms; of it only the change,
   scaled to the same size in every band. Echo, distance, another microphone and automatic gain change levels, but
   hardly when they change. The cross-correlation of all bands (one FFT) is divided by the energy both sounds
   have in the overlap and weighted by the square root of its length, so a short overlap must match better
   than a long one. Overlaps under 1.5 s do not count. Offsets 4 deviations above the rest are candidates, at
   most 12.
2. **Fine.** Around each candidate up to 64 pieces of 4 s are compared with GCC-PHAT. The pieces must
   agree within 3 ms on a line: its value in the middle of the overlap is the offset, its slope (up to
   200 ppm) the drift of the clocks. The candidate whose pieces stand out most wins. That is what tells
   one bar of a song from the next.
3. When the waves confirm nothing, a candidate 12 deviations out is taken as it is: a distant
   microphone in a large room, accurate to the echo.

**Measured** (2026-12-27; five synthetic voices and a real one, synthetic music; the camera's copy with
0.6 s of echo, a narrow band, automatic gain and coloured noise at +10, 0 and -5 dB; 179 pairs):

| Case | Result |
|---|---|
| Speech, overlap of 6 s and more, noise up to 5 dB louder than the voice | all found, 0.02 ms off |
| Speech, 3 s | found, except 1 of 4 voices at -5 dB |
| Music played live, 6 s and 60 s | all found, 0.02 ms off |
| Reverberant hall (1.5 s, direct sound at a tenth) | 23 ms off |
| 700 s with clocks 50 and 100 ppm apart; 70 min with 80 ppm | exact in the middle, drift right |
| Unrelated: same voice, other voice, same tempo, other tempo, noise, silence, hum | no false match |
| A sample-exact loop | may be off by whole bars: the bars are the same |
| Overlap of 2 s | not found |

Two clips of about an hour take 0.7 s to compare, plus the time to decode them.

## 4. Edit (`app-core`, `command/sync.rs`)

- `sync_plan(project, clips)`: linked clips count as one, heard through the longest member with
  sound, so a camera with detached sound works. `NothingToEdit` without two, or when none can move.
- `SyncClips { places: [SyncTo { clip, fixed, offset }] }`: offsets count from the clip that stays, so
  moving clips while the job runs does no harm. Linked clips move along. Less than 1 ms from its place a clip stays.
  Uses `place_or_bump`, taken out of `follow_main`. One command, not a `Batch` of `MoveClips`: those fail on
  an overlap, also of two clips that swap places, and cannot begin before 0.

## 5. IPC and job

`start_audio_sync(clips) -> JobId`; `JobKind::AudioSync` on its own below-normal thread, one at a time
(`busy`); stage `comparingSounds`. `invalidEdit`: nothing to sync, or a clip over 3 h. `AudioSyncReport {
job_id, synced, unmatched, trimmed, drift }` comes before `job-finished`, also when nothing matched. A clip trimmed,
retimed or deleted meanwhile gives `stale`. Quit cancels.

## 6. UI

`features/audio-sync/audioSync.ts` (when it is offered, the job, the toast), action `sync-by-audio`.

## 7. Tests

`engine`: noisy distant camera both ways round, short clips and overlaps, steady music, drift, unrelated sounds, silence and hum.
`app-core`: plan, move, cut at 0, links, bump, swap, lock; every edit undone and redone. `src-tauri`: WAVs
through the job to the timeline, no match, stale, refusals. Vitest: when it is offered, the toasts. E2E: `32-audio-sync`.
**Manual, open:** a real phone and a real recorder.
