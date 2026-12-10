/**
 * Adding shapes (design `stickers-shapes.md` §2, §6; F2.75): the timeline's Shape menu, Edit →
 * Add shape and the media bin. Rust picks the track (`Placement.overlay`), the length and the
 * history entry; the UI only says which kind.
 */
import { type ClipId, commands, type ShapeKind } from "@/bindings";
import { run } from "@/stores/appStore";
import { playheadStore } from "@/stores/playheadStore";
import { setSelection } from "@/stores/selectionStore";

import { defaultShapeStyle } from "./shapeStyle";

/**
 * A default shape of `kind` at the playhead on the topmost free overlay video track (or a new
 * one): one `addShape` history entry. The new clip is selected.
 */
export async function addShape(kind: ShapeKind): Promise<ClipId | null> {
  const ids = await run(
    commands.addClips([{ kind: "shape", style: defaultShapeStyle(kind) }], {
      kind: "overlay",
      at: playheadStore.getState().time,
    }),
  );
  const [clip] = ids ?? [];
  if (!clip) return null;
  setSelection([clip]);
  return clip;
}
