/**
 * Which timeline is open: the main one or the inside of a compound clip (F2.90, design
 * `compound-group-speed-curves.md` §4.2). Rust owns the path (`ProjectView.openCompounds`) and
 * undo can change it too; this only reads it and asks for another one.
 */
import { type ClipId, commands, type CompoundCrumb } from "@/bindings";
import { useAppStore } from "@/stores/appStore";
import { afterSeeks, applyTick } from "@/stores/playheadStore";
import { type ProjectState, useProjectStore } from "@/stores/projectStore";

const MAIN: readonly CompoundCrumb[] = [];

/** The open compounds, outermost first; empty (always the same list) on the main timeline. */
export function openCompoundsOf(state: ProjectState | null): readonly CompoundCrumb[] {
  const crumbs = state?.project.openCompounds;
  return crumbs && crumbs.length > 0 ? crumbs : MAIN;
}

/** Names the open timeline: equal for the same place in the same project. */
export function timelineKey(state: ProjectState | null): string {
  return openCompoundsOf(state)
    .map((crumb) => crumb.clip)
    .join("/");
}

/**
 * Opens the timeline at `path` (clip ids from the main timeline inwards, `[]` = the main one) and
 * resolves once the project and playhead stores show it: `true`, or `false` after a reported error.
 */
export async function openTimeline(path: readonly ClipId[]): Promise<boolean> {
  try {
    // A seek still under way is meant for the timeline shown now.
    await afterSeeks();
    await commands.openCompound([...path]);
    // The events bring both as well, but may arrive after the command's answer.
    const [project, playback] = await Promise.all([commands.getProject(), commands.getPlayback()]);
    useProjectStore.getState().apply(project);
    applyTick(playback);
    return true;
  } catch (error) {
    useAppStore.getState().reportError(error);
    return false;
  }
}

/** Back to the main timeline; `true` at once when it is open already. */
export async function showMainTimeline(): Promise<boolean> {
  if (openCompoundsOf(useProjectStore.getState().state).length === 0) return true;
  return openTimeline([]);
}
