/**
 * Plays a part of the timeline or of a media item and pauses at its end: on the first
 * `playback-tick` at or after it. The user's own pause, a jump away or another target ends the watch.
 */
import type { MediaId, Time } from "@/bindings";
import { pausePlayback, togglePlayback } from "@/features/preview/transport";
import { FLICKS_PER_SECOND } from "@/lib/time";
import {
  afterSeeks,
  type PlayheadState,
  playheadStore,
  previewMedia,
  seekSource,
  seekTo,
} from "@/stores/playheadStore";

/** Between two ticks playback moves less than this, and a seek lands within a frame; a jump is longer. */
const JUMP = FLICKS_PER_SECOND;

let stopWatching: () => void = () => undefined;

/** The transport of `media` (`null`: the timeline), or `null` while the preview shows something else. */
function transportOf(s: PlayheadState, media: MediaId | null) {
  if (media === null) return s.source === null ? s : null;
  return s.source?.media === media ? s.source : null;
}

function play(media: MediaId | null, start: Time, end: Time): void {
  stopWatching();
  let live = true;
  let started = false;
  const unsubscribe = playheadStore.subscribe((s) => {
    const transport = transportOf(s, media);
    if (!transport || transport.time < start - JUMP || transport.time > end + JUMP) stop();
    else if (transport.state !== "playing") {
      if (started) stop();
    } else {
      started = true;
      if (transport.time >= end) {
        stop();
        pausePlayback();
      }
    }
  });
  const stop = () => {
    live = false;
    unsubscribe();
  };
  stopWatching = stop;
  void afterSeeks().then(() => {
    if (live && transportOf(playheadStore.getState(), media)?.state === "paused") togglePlayback();
  });
}

/** Plays the timeline from `start` to `end`. */
export function playTimeline(start: Time, end: Time): void {
  seekTo(start, "exact");
  play(null, start, end);
}

/** Plays `media` alone from `start` to `end` (media times). */
export function playMedia(media: MediaId, start: Time, end: Time): void {
  previewMedia(media);
  seekSource(start);
  play(media, start, end);
}
