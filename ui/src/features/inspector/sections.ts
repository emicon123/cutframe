/**
 * The selection-driven inspector (clip-speed-audio design §6): which sections show for the
 * selected clips and which clips each one edits. Pure; the registry with the section components
 * is `registry.ts`.
 */
import type { ComponentType } from "react";

import type {
  ClipId,
  ClipView_Serialize,
  MediaView_Serialize,
  ProjectView_Serialize,
  ShapeStyle,
  TextStyle,
  TrackView_Serialize,
} from "@/bindings";
import { isRetimableKind } from "@/features/timeline/retime";

/** A selected clip with its track and media (`null` for colour and text clips). */
export type InspectorItem = {
  clip: ClipView_Serialize;
  track: TrackView_Serialize;
  media: MediaView_Serialize | null;
};

/** The selected clips in timeline order (top track first), with their tracks and media. */
export function inspectorItems(
  project: Pick<ProjectView_Serialize, "tracks" | "media">,
  selected: readonly ClipId[],
): InspectorItem[] {
  if (selected.length === 0) return [];
  const wanted = new Set(selected);
  const media = new Map(project.media.map((item) => [item.id, item]));
  return project.tracks.flatMap((track) =>
    track.clips
      .filter((clip) => wanted.has(clip.id))
      .map((clip) => ({
        clip,
        track,
        media:
          clip.source.kind === "media" || clip.source.kind === "freeze"
            ? (media.get(clip.source.media) ?? null)
            : null,
      })),
  );
}

export type SectionProps = {
  /** The selected clips this section edits (at least one). */
  targets: readonly InspectorItem[];
  project: ProjectView_Serialize;
};

/**
 * One inspector section. Register it once in `SECTIONS` (`registry.ts`); the shell shows it for
 * every selection it applies to.
 */
export type InspectorSection = {
  id: string;
  title: string;
  /** Whether the section edits this clip. */
  applies: (item: InspectorItem) => boolean;
  /** Only for exactly one clip it applies to (its command takes one clip, e.g. `trimClip`). */
  single?: boolean;
  /** Only for one selected item (a clip or a whole link group); edits its first clip. */
  oneGroup?: boolean;
  Component: ComponentType<SectionProps>;
};

/** The clips that draw: position, scale, rotation, opacity, flip (Transform section). */
export const hasVisual = (item: InspectorItem): boolean => item.clip.visual != null;

/**
 * The clips that show a picture: one from a media file (video, image, freeze frame) or a compound
 * clip's: crop and fit. Colour and text clips are canvas-sized and ignore them.
 */
export const hasPicture = (item: InspectorItem): boolean =>
  hasVisual(item) && (item.media != null || item.clip.source.kind === "compound");

/** Adjustment clips (F2.34): they draw nothing; only their Filter and Adjust tabs edit them. */
export const isAdjustment = (item: InspectorItem): boolean => item.clip.source.kind === "adjustment";

/** The clips a filter and `adjust` go on: clips that draw, and adjustment clips (task 0540). */
export const hasLooks = (item: InspectorItem): boolean => hasVisual(item) || isAdjustment(item);

/** The clips that play sound: volume and fades (Audio section). */
export const hasAudio = (item: InspectorItem): boolean => item.clip.audio != null;

/** Video, audio and compound clips: speed, preserve pitch and reverse (Speed section). */
export const isRetimableItem = (item: InspectorItem): boolean =>
  item.clip.source.kind === "compound" ||
  (item.clip.source.kind === "media" &&
    // A looping sticker ignores speed and direction (design `stickers-shapes.md` §3.2).
    item.clip.source.loopLen == null &&
    isRetimableKind(item.media?.kind));

/** Titles: the Text section and the style sections (design `text.md` §2). */
export const isText = (item: InspectorItem): boolean => item.clip.source.kind === "text";

/** Shapes: the Shape section (design `stickers-shapes.md` §6, F2.75). */
export const isShape = (item: InspectorItem): boolean => item.clip.source.kind === "shape";

/** A shape's style; `null` for other clips. */
export function shapeStyleOf(item: InspectorItem): ShapeStyle | null {
  return item.clip.source.kind === "shape" ? item.clip.source.style : null;
}

/** Captions: text clips on a caption track (batch styling, presets, highlight; F3.03, F3.04). */
export const isCaption = (item: InspectorItem): boolean => isText(item) && item.track.kind === "caption";

/** A title's style; `null` for other clips. */
export function textStyleOf(item: InspectorItem): TextStyle | null {
  return item.clip.source.kind === "text" ? item.clip.source.style : null;
}

/** Images, colour cards and freeze frames: a length typed by hand (Duration section). */
export const hasStillDuration = (item: InspectorItem): boolean => {
  const { kind } = item.clip.source;
  return kind === "color" || kind === "freeze" || (kind === "media" && item.media?.kind === "image");
};

export type VisibleSection = { section: InspectorSection; targets: InspectorItem[] };

/**
 * The sections the selection has in common, each with the clips it edits. A link group counts as
 * one selected item (clicking a clip selects its group): a section shows when every selected
 * group has a clip it applies to, so a video with its detached audio still shows Audio and
 * Speed, while a video plus a colour card shows only what both have.
 */
export function visibleSections(
  sections: readonly InspectorSection[],
  items: readonly InspectorItem[],
): VisibleSection[] {
  if (items.length === 0) return [];
  const groups = linkGroups(items);
  return sections.flatMap((section) => {
    const targets = items.filter(section.applies);
    if (!inEveryGroup(groups, section.applies) || (section.single && targets.length !== 1)) return [];
    // A link group (`groups` is keyed by link id) counts as one item, so a clip and its detached
    // audio still show the per-clip sections; the section edits the group's first clip.
    if (section.oneGroup && groups.size !== 1) return [];
    return [{ section, targets }];
  });
}

/** Whether a section for clips that `applies` shows for `items` (see `visibleSections`). */
export const hasCommon = (
  items: readonly InspectorItem[],
  applies: (item: InspectorItem) => boolean,
): boolean => items.length > 0 && inEveryGroup(linkGroups(items), applies);

const inEveryGroup = (
  groups: ReadonlyMap<string, InspectorItem[]>,
  applies: (item: InspectorItem) => boolean,
): boolean => [...groups.values()].every((group) => group.some(applies));

/** `items` by link group; an unlinked clip is a group of its own. */
function linkGroups(items: readonly InspectorItem[]): Map<string, InspectorItem[]> {
  const groups = new Map<string, InspectorItem[]>();
  for (const item of items) {
    const key = item.clip.link ?? item.clip.id;
    const group = groups.get(key);
    if (group) group.push(item);
    else groups.set(key, [item]);
  }
  return groups;
}

/** A value of the edited clips: the first one's, and whether the others differ from it. */
export type Shared<T> = { value: T; mixed: boolean };

export function shared<T>(
  items: readonly InspectorItem[],
  get: (item: InspectorItem) => T,
  fallback: T,
): Shared<T> {
  const [first] = items;
  if (!first) return { value: fallback, mixed: false };
  const value = get(first);
  return { value, mixed: items.some((item) => get(item) !== value) };
}

/** Edits of clips on a locked track fail (`trackLocked`), so their controls are disabled. */
export function anyLocked(items: readonly InspectorItem[]): boolean {
  return items.some((item) => item.track.locked);
}

/**
 * The primary item of a multi-selection: the first selected one (selection order) among `targets`,
 * else the first target. Sections that send a whole sub-style use its value as the base of the
 * edit.
 */
export function primaryOf<T extends { clip: { id: string } }>(
  targets: readonly T[],
  selection: readonly string[],
): T | undefined {
  for (const id of selection) {
    const target = targets.find((item) => item.clip.id === id);
    if (target) return target;
  }
  return targets[0];
}
