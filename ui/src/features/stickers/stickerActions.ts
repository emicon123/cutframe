/**
 * Adding own stickers (design `stickers-shapes.md` §2, §6; F2.73): the media bin's `+` menu, a
 * media item's context menu and File → Add sticker.
 *
 * The dialog picks media files (PNG, GIF, APNG, animated WebP, ...) and starts the normal import
 * job, so the media bin shows its progress; the imported — or already imported — items are then
 * placed at the playhead, in order, on overlay video tracks (`Placement.overlay`). One undo step
 * removes the clips; the media stays imported, like every import.
 */
import { commands, type MediaId } from "@/bindings";
import { importJobForPlacement, importPathsForPlacement } from "@/features/media-bin/importActions";
import { addMediaClips } from "@/features/timeline/addActions";
import { t } from "@/i18n";
import { takeQueuedPaths } from "@/lib/dialogs";
import { run } from "@/stores/appStore";
import { playheadStore } from "@/stores/playheadStore";

/**
 * The media bin's add action, a media item's context menu item and File → Add sticker: pick files
 * and add them at the playhead. Resolves the placed media (empty when nothing was picked or the
 * import failed).
 */
export async function addStickerFromDialog(): Promise<MediaId[]> {
  // In an e2e build a queued answer replaces the native dialog, so the paths import directly.
  const queued = takeQueuedPaths({ rustDialog: "importMediaDialog" });
  const media =
    queued !== undefined
      ? await importPathsForPlacement(queued)
      : await importJobForPlacement(await run(commands.importMediaDialog(t.mediaBin.filterLabel)));
  if (media.length === 0) return [];
  await addMediaClips(media, { kind: "overlay", at: playheadStore.getState().time });
  return media;
}
