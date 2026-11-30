/**
 * Adding and opening titles (design `text.md` §2): `T`, Edit → Add text and the timeline's Text
 * button add one at the playhead; double-click (timeline, preview) and Enter open the docked
 * editor on a selected title. Rust picks the track (`Placement.overlay`) and the default style.
 */
import { type ClipId, commands, type TextStyle } from "@/bindings";
import { t } from "@/i18n";
import { run } from "@/stores/appStore";
import { playheadStore } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { selectionStore, setSelection } from "@/stores/selectionStore";

import { openTextEditor } from "./textEditStore";

/** What finding a title needs of a track. */
export type TextTrack = {
  clips: readonly { id: ClipId; source: { kind: string } }[];
};

/** Whether `clip` is a title on one of `tracks`. */
export function isTextClip(tracks: readonly TextTrack[], clip: ClipId): boolean {
  return tracks.some((track) => track.clips.some((c) => c.id === clip && c.source.kind === "text"));
}

/** The one title among the selected clips, or `null` when there is none or several. */
export function selectedTextClip(tracks: readonly TextTrack[], selected: readonly ClipId[]): ClipId | null {
  const titles = selected.filter((id) => isTextClip(tracks, id));
  return titles.length === 1 ? (titles[0] ?? null) : null;
}

/**
 * A title with the localised placeholder at the playhead, on the topmost free text track (or a
 * new one): one `addText` history entry. The new clip is selected and the docked editor opens
 * with its text selected.
 */
export async function addTextAtPlayhead(style: TextStyle | null = null): Promise<ClipId | null> {
  const ids = await run(
    commands.addClips([{ kind: "text", content: t.text.placeholder, style }], {
      kind: "overlay",
      at: playheadStore.getState().time,
    }),
  );
  const [clip] = ids ?? [];
  if (!clip) return null;
  setSelection([clip]);
  openTextEditor(clip, { selectAll: true });
  return clip;
}

/** Opens the docked editor on `clip` when it is a title; `false` otherwise. */
export function editTextClip(tracks: readonly TextTrack[], clip: ClipId): boolean {
  if (!isTextClip(tracks, clip)) return false;
  openTextEditor(clip);
  return true;
}

/** Enter, Edit → Edit text: the docked editor on the one selected title. */
export function editSelectedText(): void {
  const tracks = useProjectStore.getState().state?.project.tracks ?? [];
  const clip = selectedTextClip(tracks, selectionStore.getState().clips);
  if (clip) openTextEditor(clip);
}
