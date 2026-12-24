/** What the speech tools cut (design `speech-tools.md` §3.2, §4.1): a speech track, and the picture. */
import { commands, type SpeechTrack, type TrackId } from "@/bindings";
import { useProjectQuery } from "@/ipc/projectQuery";

import { useCaptionStore } from "./captionStore";

export type SpeechScope = {
  track: TrackId;
  /** The main track is cut too. */
  cutMain: boolean;
  /** There is no choice: the speech is on the main track or linked to it. */
  forced: boolean;
};

/** The user's choice where it is still possible, else Rust's default; `null` without speech. */
export function resolveScope(
  tracks: readonly SpeechTrack[],
  preferred: TrackId | null,
  cutMain: boolean,
): SpeechScope | null {
  const found =
    tracks.find((each) => each.track === preferred) ?? tracks.find((each) => each.isDefault) ?? tracks[0];
  if (!found) return null;
  return { track: found.track, cutMain: found.forcesMain || cutMain, forced: found.forcesMain };
}

export type SpeechScopeState = {
  /** `null` until Rust has answered. */
  tracks: readonly SpeechTrack[] | null;
  scope: SpeechScope | null;
};

export function useSpeechScope(): SpeechScopeState {
  const tracks = useProjectQuery("speechTracks", () => commands.getSpeechTracks());
  const preferred = useCaptionStore((s) => s.speechTrack);
  const cutMain = useCaptionStore((s) => s.cutMain);
  return { tracks, scope: tracks && resolveScope(tracks, preferred, cutMain) };
}
