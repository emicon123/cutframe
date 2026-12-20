/**
 * Extract audio (F2.77, design `audio-basics.md` §6.5): writes the sound of video items to WAV
 * files that join the media panel as one undo step. The job shows in the media panel like an
 * import (progress, Cancel, the import's result toast), because it ends with the same
 * `media-job-report`.
 */
import { commands, type MediaId, type MediaView_Serialize } from "@/bindings";
import { run } from "@/stores/appStore";
import { useImportStore } from "@/stores/importStore";

/** What the pick needs of a media item. */
export type ExtractableMedia = Pick<MediaView_Serialize, "id" | "kind" | "audio" | "status">;

/** The items of `selected` (in that order) that have sound to extract: online videos with audio. */
export function extractableMedia(
  media: readonly ExtractableMedia[],
  selected: readonly MediaId[],
): MediaId[] {
  const byId = new Map(media.map((item) => [item.id, item]));
  return selected.filter((id) => {
    const item = byId.get(id);
    return item !== undefined && item.kind === "video" && item.audio !== null && item.status === "online";
  });
}

/** Starts the extract job for `ids` and tracks it in the media panel. */
export async function extractAudio(ids: readonly MediaId[]): Promise<void> {
  if (ids.length === 0) return;
  const id = await run(commands.extractAudio([...ids]));
  if (id) useImportStore.getState().dispatch({ type: "started", id });
}
