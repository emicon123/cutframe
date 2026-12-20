/**
 * Beat markers (design `audio-basics.md` §2, §6.6, F2.85): **B** puts a clip marker in the beat
 * colour on the audio clip under the playhead, also while playing. Pure: which clip it goes on.
 */
import type { ClipId, Time, TrackId, TrackKind } from "@/bindings";

/** The colour of beat markers (`#rrggbbaa`, as `Rgba8` serialises). */
export const BEAT_MARKER_COLOR = "#22d3eeff";

/** What the pick needs of a clip. */
export type BeatClip = { id: ClipId; start: Time; duration: Time; audio?: unknown };

/** What the pick needs of a track. */
export type BeatTrack = { id: TrackId; kind: TrackKind; locked: boolean; clips: readonly BeatClip[] };

const under = (clip: BeatClip, at: number) => clip.start <= at && at < clip.start + clip.duration;
const sounds = (clip: BeatClip) => clip.audio != null;

/**
 * The clip a beat marker at `at` goes on: a selected clip with sound under the playhead; else the
 * topmost clip on an audio track under it; else the main track's clip with sound under it. Clips
 * on locked tracks are skipped. `null` when there is none.
 */
export function beatTarget(
  tracks: readonly BeatTrack[],
  mainTrack: TrackId,
  selection: readonly ClipId[],
  at: number,
): BeatClip | null {
  const open = tracks.filter((track) => !track.locked);
  const selected = new Set(selection);
  for (const track of open)
    for (const clip of track.clips) if (selected.has(clip.id) && sounds(clip) && under(clip, at)) return clip;
  for (const track of open) {
    if (track.kind !== "audio") continue;
    const clip = track.clips.find((c) => sounds(c) && under(c, at));
    if (clip) return clip;
  }
  const main = open.find((track) => track.id === mainTrack);
  return main?.clips.find((c) => sounds(c) && under(c, at)) ?? null;
}

/** The clip-local offset of a beat marker for the playhead at `at` (whole flicks, inside the clip). */
export function beatOffset(clip: Pick<BeatClip, "start" | "duration">, at: number): Time {
  return Math.min(Math.max(0, Math.round(at - clip.start)), clip.duration);
}
