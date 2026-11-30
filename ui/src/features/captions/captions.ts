/**
 * What the captions panel, the inspector and the export dialog read from caption tracks (design
 * `captions.md` §2, §6). Pure functions over the project mirror: Rust owns every rule (split and
 * merge validity, word timings), these only decide what to offer and what ids to send.
 */
import type { ClipId, ProjectSettings, Time, TrackId, TrackKind } from "@/bindings";

/** What these helpers need of a clip. */
export type CaptionClip = {
  id: ClipId;
  start: Time;
  duration: Time;
  source: { kind: string; content?: string; words?: readonly unknown[] };
  visual?: { position: { value: { x: number | null; y: number | null } } } | null;
};

/** What these helpers need of a track. */
export type CaptionTrack = {
  id: TrackId;
  kind: TrackKind;
  hidden: boolean;
  locked: boolean;
  clips: readonly CaptionClip[];
};

export const isCaptionTrack = (track: Pick<CaptionTrack, "kind">): boolean => track.kind === "caption";

export function captionTracks<T extends Pick<CaptionTrack, "kind">>(tracks: readonly T[]): T[] {
  return tracks.filter(isCaptionTrack);
}

/**
 * The caption track the panel shows: `preferred` while it still exists, else the topmost caption
 * track, `null` without one.
 */
export function pickTrack<T extends Pick<CaptionTrack, "id" | "kind">>(
  tracks: readonly T[],
  preferred: TrackId | null,
): T | null {
  const captions = captionTracks(tracks);
  return captions.find((track) => track.id === preferred) ?? captions[0] ?? null;
}

/** One line of the captions panel. */
export type CaptionRow = {
  id: ClipId;
  /** 1-based, in time order. */
  number: number;
  start: Time;
  end: Time;
  text: string;
  /** Has word timings, so the karaoke highlight can show (F3.04). */
  timed: boolean;
};

/** The text clips of a caption track in time order. */
export function captionRows(track: Pick<CaptionTrack, "clips">): CaptionRow[] {
  return track.clips
    .filter((clip) => clip.source.kind === "text")
    .toSorted((a, b) => a.start - b.start)
    .map((clip, index) => ({
      id: clip.id,
      number: index + 1,
      start: clip.start,
      end: clip.start + clip.duration,
      text: clip.source.content ?? "",
      timed: (clip.source.words?.length ?? 0) > 0,
    }));
}

const encoder = new TextEncoder();

/**
 * The UTF-8 byte offset of UTF-16 index `index` in `text`: `split_caption` takes bytes (Rust
 * strings), the DOM caret counts UTF-16 code units. An index inside a surrogate pair moves to the
 * pair's start, so the offset is always on a character boundary.
 */
export function utf8Offset(text: string, index: number): number {
  let at = Math.max(0, Math.min(index, text.length));
  const code = text.charCodeAt(at - 1);
  if (at > 0 && at < text.length && code >= 0xd800 && code <= 0xdbff) at -= 1;
  return encoder.encode(text.slice(0, at)).length;
}

/** Whether a caret at UTF-16 `index` leaves text on both sides (Rust rejects a blank half). */
export function canSplitAt(text: string, index: number): boolean {
  return text.slice(0, index).trim() !== "" && text.slice(index).trim() !== "";
}

/**
 * The clips *Merge* sends for the panel's selection (design §2): two or more selected rows that are
 * consecutive (in time order, gaps allowed), or one selected row with the next one. `null` when
 * there is nothing to merge (non-consecutive rows, the last row alone).
 */
export function mergeTargets(rows: readonly CaptionRow[], selected: readonly ClipId[]): ClipId[] | null {
  const wanted = new Set(selected);
  const indices = rows.flatMap((row, index) => (wanted.has(row.id) ? [index] : []));
  const [first] = indices;
  if (first === undefined) return null;
  if (indices.length === 1) {
    const next = rows[first + 1];
    const row = rows[first];
    return next && row ? [row.id, next.id] : null;
  }
  const consecutive = indices.every((index, i) => i === 0 || index === (indices[i - 1] ?? -2) + 1);
  return consecutive ? indices.flatMap((index) => rows[index]?.id ?? []) : null;
}

/** The caption track that holds `clip`, if any. */
export function trackOfCaption<T extends CaptionTrack>(tracks: readonly T[], clip: ClipId): T | null {
  return tracks.find((track) => isCaptionTrack(track) && track.clips.some((c) => c.id === clip)) ?? null;
}

/**
 * *Merge captions* for the global selection (Ctrl+M, Edit menu): the selected captions of the
 * first selected clip's caption track, by `mergeTargets`. `null` when that does not apply or the
 * track is locked.
 */
export function mergeForSelection(
  tracks: readonly CaptionTrack[],
  selected: readonly ClipId[],
): ClipId[] | null {
  const [first] = selected;
  const track = first === undefined ? null : trackOfCaption(tracks, first);
  if (!track || track.locked) return null;
  return mergeTargets(captionRows(track), selected);
}

/**
 * The clips a text style edit goes to (F3.03): with *Apply to all captions on this track* on, every
 * clip of each caption track an edited clip is on; otherwise (and for titles) the edited clips.
 * In track order, without duplicates.
 */
export function styleTargets(
  items: readonly { clip: { id: ClipId }; track: Pick<CaptionTrack, "id" | "kind" | "clips"> }[],
  applyToAll: boolean,
): ClipId[] {
  const ids = new Set<ClipId>();
  for (const { clip, track } of items) {
    if (applyToAll && isCaptionTrack(track)) {
      for (const each of track.clips) if (each.source.kind === "text") ids.add(each.id);
    } else ids.add(clip.id);
  }
  return [...ids];
}

/** Every text clip of a track (batch styling, the position slider). */
export function trackCaptionIds(track: Pick<CaptionTrack, "clips">): ClipId[] {
  return track.clips.filter((clip) => clip.source.kind === "text").map((clip) => clip.id);
}

/** The export dialog's read-only line (F3.06): caption tracks burned in and hidden ones. */
export function burnInSummary(tracks: readonly Pick<CaptionTrack, "kind" | "hidden" | "clips">[]): {
  burned: number;
  hidden: number;
} {
  const captions = captionTracks(tracks).filter((track) => track.clips.length > 0);
  const hidden = captions.filter((track) => track.hidden).length;
  return { burned: captions.length - hidden, hidden };
}

/** Characters per caption line (design §2): fewer on a vertical canvas, where lines are narrower. */
export function defaultMaxChars(settings: Pick<ProjectSettings, "width" | "height">): number {
  return settings.height > settings.width ? 20 : 32;
}

export type CaptionPosition = "top" | "middle" | "bottom";

export const CAPTION_POSITIONS: readonly CaptionPosition[] = ["top", "middle", "bottom"];

/**
 * `positionY` of new captions: canvas heights from the centre, down. On a vertical canvas the
 * bottom stays clear of the YouTube Shorts buttons and title.
 */
export function positionY(
  position: CaptionPosition,
  settings: Pick<ProjectSettings, "width" | "height">,
): number {
  const vertical = settings.height > settings.width;
  if (position === "top") return vertical ? -0.3 : -0.38;
  if (position === "middle") return 0;
  return vertical ? 0.22 : 0.38;
}

/** The vertical position of a track's first caption (the panel's slider), 0 without one. */
export function trackPositionY(track: Pick<CaptionTrack, "clips">): number {
  const [first] = track.clips;
  return first?.visual?.position.value.y ?? 0;
}
