import { shallow } from "zustand/shallow";

import type { TrackView } from "@/bindings";

/** What the track headers show: everything of a track but its clips. */
export type HeaderTrack = Omit<TrackView, "clips">;

function withoutClips(track: TrackView): HeaderTrack {
  const header: Partial<TrackView> & HeaderTrack = { ...track };
  delete header.clips;
  return header;
}

/** `track` as in `last`, down to its strip: every project from Rust carries new objects. */
function sameHeader(track: HeaderTrack, last: HeaderTrack | undefined): boolean {
  return (
    last !== undefined &&
    shallow({ ...track, audio: null }, { ...last, audio: null }) &&
    JSON.stringify(track.audio) === JSON.stringify(last.audio)
  );
}

/**
 * A selector of the tracks without their clips that answers with the same array until something
 * in it changes. Rust sends new track objects with every edit, most of which only touch clips.
 */
export function createHeaderSelector(): (tracks: readonly TrackView[]) => readonly HeaderTrack[] {
  let last: readonly HeaderTrack[] = [];
  return (tracks) => {
    const next = tracks.map(withoutClips);
    const same = next.length === last.length && next.every((track, i) => sameHeader(track, last[i]));
    if (!same) last = next;
    return last;
  };
}
