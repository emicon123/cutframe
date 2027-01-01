/**
 * What the Library's Text tab does on a click (F2.16, F2.17, F2.19; design `text-advanced.md`
 * §6.3). Rust does the work: a style applies with `setTextStyle` `preset` (every field except the
 * karaoke highlight, one undo step), a template is one `addTextTemplate` (one *Add text* entry).
 */
import { type ClipId, commands, type TextStyle } from "@/bindings";
import { localized } from "@/features/library/effects";
import { locale } from "@/i18n";
import { beginGesture } from "@/ipc/gesture";
import { run } from "@/stores/appStore";
import { playheadStore } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { selectionStore, setSelection } from "@/stores/selectionStore";

import { addTextAtPlayhead, isTextClip } from "./addText";
import type { BundledTextTemplate } from "./presets";
import { openTextEditor } from "./textEditStore";

/** The selected titles and captions (other selected clips are left alone). */
export function selectedTitles(): ClipId[] {
  const tracks = useProjectStore.getState().state?.project.tracks ?? [];
  return selectionStore.getState().clips.filter((id) => isTextClip(tracks, id));
}

/**
 * A style tile: applies `style` to the selected titles, or adds a title with it at the playhead
 * (and opens the docked editor, like `T`) when none is selected.
 */
export async function applyTextStyle(style: TextStyle): Promise<void> {
  const titles = selectedTitles();
  if (titles.length === 0) {
    await addTextAtPlayhead(style);
    return;
  }
  await beginGesture((value: TextStyle, phase) =>
    commands.setTextStyle(titles, { key: "preset", value }, phase),
  ).commit(style);
}

/**
 * A template tile: adds the template with its localised default text at the playhead, selects it
 * and opens the docked editor with the text selected.
 */
export async function addTemplate(template: BundledTextTemplate): Promise<ClipId | null> {
  const clip = await run(
    commands.addTextTemplate(
      {
        content: localized(template.text, locale),
        style: template.style,
        animations: template.animations.map(({ slot, effect }) => ({ slot, effect })),
        position: template.position,
      },
      playheadStore.getState().time,
    ),
  );
  if (!clip) return null;
  setSelection([clip]);
  openTextEditor(clip, { selectAll: true });
  return clip;
}
