/**
 * Transport actions (playback.md §2): play/pause, J/K/L shuttle and the loop toggle. The engine
 * owns the transport; the new state comes back as a `playbackTick` (`playheadStore`), so nothing
 * here changes the store. Seeks and frame steps live in `playheadStore` (they carry generations).
 */
import { commands, type ShuttleKey } from "@/bindings";
import { goToStart } from "@/features/timeline/navActions";
import { afterSeeks, logTransportError, playheadStore } from "@/stores/playheadStore";

/** Space and the Play button: play at 1x from the playhead, or pause. */
export function togglePlayback(): void {
  commands.togglePlayback().catch(logTransportError("togglePlayback"));
}

/**
 * The play-from-start button: back to the start (of the timeline, or of the media item playing
 * on its own), then play if paused; while playing it only seeks. Play waits for the seek, so the
 * engine never starts from the old playhead.
 */
export function playFromStart(): void {
  const s = playheadStore.getState();
  const playing = (s.source?.state ?? s.state) === "playing";
  goToStart();
  if (!playing) void afterSeeks().then(togglePlayback);
}

/** J (`reverse`), K (`pause`), L (`forward`); repeated J or L presses speed up to 8x. */
export function shuttle(key: ShuttleKey): void {
  commands.shuttle(key).catch(logTransportError("shuttle"));
}

/** The loop button: loop the whole timeline on or off. */
export function toggleLoop(): void {
  commands.setLoop(!playheadStore.getState().looping).catch(logTransportError("setLoop"));
}

/** A press on the picture while playing (preview-manipulation.md §2): pause, nothing else. */
export function pausePlayback(): void {
  commands.pausePlayback().catch(logTransportError("pausePlayback"));
}
