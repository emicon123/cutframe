/**
 * Compound clips on the timeline (F2.90, design `compound-group-speed-curves.md` §4): what combine,
 * uncombine and open offer for a selection, and the commands behind them. The rules are pure; Rust
 * validates again and stays the source of truth.
 */
import {
  type AudioProps_Serialize,
  type ClipId,
  type ClipView_Serialize,
  commands,
  type TrackView_Serialize,
} from "@/bindings";
import { isOffDefault, VISUAL_KEYS } from "@/features/inspector/transformValues";
import { t } from "@/i18n";
import { errorToast, logError } from "@/ipc/errors";
import { run } from "@/stores/appStore";
import { openCompoundsOf, openTimeline } from "@/stores/openTimeline";
import { useProjectStore } from "@/stores/projectStore";
import { selectionStore, setSelection } from "@/stores/selectionStore";
import { showToast } from "@/stores/toastStore";

import { findClip } from "./linking";
import { NORMAL_SPEED } from "./retime";
import { withCompanions } from "./selection";

type Tracks = readonly TrackView_Serialize[];

/**
 * Whether `selected` can become a compound clip: `null` when nothing in it (with its linked and
 * grouped clips) draws, `"notNeighbours"` when an unselected main clip lies between selected ones.
 */
export function combineState(
  tracks: Tracks,
  mainTrack: string | undefined,
  selected: readonly ClipId[],
): "ready" | "notNeighbours" | null {
  if (selected.length === 0) return null;
  const members = new Set(withCompanions(tracks, selected));
  const draws = tracks.some((track) =>
    track.clips.some((clip) => members.has(clip.id) && clip.visual != null),
  );
  if (!draws) return null;
  const main = tracks.find((track) => track.id === mainTrack)?.clips ?? [];
  const places = main.flatMap((clip, index) => (members.has(clip.id) ? [index] : []));
  const span = (places.at(-1) ?? 0) - (places[0] ?? 0) + 1;
  return places.length > 0 && span !== places.length ? "notNeighbours" : "ready";
}

/** The one compound clip among `selected`, which uncombine and open act on; `null` otherwise. */
export function selectedCompound(tracks: Tracks, selected: readonly ClipId[]): ClipId | null {
  if (selected.length === 0) return null;
  const wanted = new Set(selected);
  const found = tracks.flatMap((track) =>
    track.clips.filter((clip) => wanted.has(clip.id) && clip.source.kind === "compound"),
  );
  return found.length === 1 ? (found[0]?.id ?? null) : null;
}

/** Whether a compound plays at another speed, along a curve or backwards: it cannot be uncombined. */
export function isRetimedCompound(clip: Pick<ClipView_Serialize, "source" | "speedCurve">): boolean {
  const { source } = clip;
  return (
    source.kind === "compound" && (source.speed !== NORMAL_SPEED || source.reverse || clip.speedCurve != null)
  );
}

const plainAudio = (audio: AudioProps_Serialize) =>
  audio.volume.value === 1 &&
  !audio.volume.keyframes?.length &&
  audio.fadeIn === 0 &&
  audio.fadeOut === 0 &&
  (audio.pan ?? 0) === 0 &&
  audio.channels === "stereo";

/** Whether the user set something on the compound itself, which uncombining drops (§4.4). */
export function hasOwnSettings(clip: ClipView_Serialize): boolean {
  const { visual, audio, animations } = clip;
  return (
    clip.effects.length > 0 ||
    clip.markers.length > 0 ||
    Object.keys(animations).length > 0 ||
    (visual != null && VISUAL_KEYS.some((key) => isOffDefault(visual, key))) ||
    (audio != null && !plainAudio(audio))
  );
}

/** The first numbered name that no clip in view and no open compound has. */
export function compoundName(used: Iterable<string>): string {
  const taken = new Set(used);
  let n = 1;
  while (taken.has(t.timeline.compound.name(n))) n++;
  return t.timeline.compound.name(n);
}

/** Alt+G: the selection (with its companions) becomes one compound clip, which is then selected. */
export async function combineSelection(): Promise<void> {
  const state = useProjectStore.getState().state;
  if (!state) return;
  const { tracks, mainTrack } = state.project;
  const clips = [...selectionStore.getState().clips];
  if (combineState(tracks, mainTrack, clips) === "notNeighbours") {
    showToast({
      tone: "info",
      text: t.timeline.compound.combineFailed,
      detail: t.timeline.compound.notNeighbours,
    });
    return;
  }
  const names = [
    ...tracks.flatMap((track) => track.clips.map((clip) => clip.name)),
    ...openCompoundsOf(state).map((crumb) => crumb.name),
  ];
  try {
    setSelection([await commands.combineClips(clips, compoundName(names))]);
  } catch (error) {
    logError(error);
    showToast(errorToast(error, t.timeline.compound.combineFailed));
  }
}

/**
 * Alt+Shift+G: the clips inside the selected compound come back and are selected. A retimed
 * compound is refused with the reason; settings that go away with the compound are named.
 */
export async function uncombineSelection(): Promise<void> {
  const tracks = useProjectStore.getState().state?.project.tracks ?? [];
  const id = selectedCompound(tracks, selectionStore.getState().clips);
  const clip = id === null ? undefined : findClip(tracks, id)?.clip;
  if (!clip) return;
  if (isRetimedCompound(clip)) {
    showToast({
      tone: "info",
      text: t.timeline.compound.uncombineRefused,
      detail: t.timeline.compound.retimed,
    });
    return;
  }
  const dropped = hasOwnSettings(clip);
  const back = await run(commands.uncombineClip(clip.id));
  if (back === undefined) return;
  setSelection(back);
  if (dropped)
    showToast({
      tone: "info",
      text: t.timeline.compound.uncombined,
      detail: t.timeline.compound.settingsDropped,
    });
}

/** Opens `clip` of the open timeline for editing inside; nothing for other clips. */
export async function openCompoundClip(clip: ClipId): Promise<void> {
  const state = useProjectStore.getState().state;
  const found = findClip(state?.project.tracks ?? [], clip);
  if (found?.clip.source.kind !== "compound") return;
  await openTimeline([...openCompoundsOf(state).map((crumb) => crumb.clip), clip]);
}

/** Edit → Open compound clip. */
export async function openSelectedCompound(): Promise<void> {
  const tracks = useProjectStore.getState().state?.project.tracks ?? [];
  const clip = selectedCompound(tracks, selectionStore.getState().clips);
  if (clip) await openCompoundClip(clip);
}
