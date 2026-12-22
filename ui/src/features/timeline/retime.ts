/**
 * Speed, reverse and freeze frames on the timeline (clip-speed-audio design §2, §6): which clips
 * can be retimed, the timeline badges, and the targets of the freeze-frame and reverse actions.
 * Pure functions over the track list; Rust validates again and stays the source of truth.
 */
import type { ClipId, ClipSource, MediaId, MediaKind, Speed, SpeedCurveView, TrackKind } from "@/bindings";
import { t } from "@/i18n";

/** `Speed` is a percent of normal: 100 = 1×, within 10 ..= 10,000 (0.1× ..= 100×). */
export const NORMAL_SPEED: Speed = 100;
export const MIN_SPEED: Speed = 10;
export const MAX_SPEED: Speed = 10_000;
/** Voices faster than this are silent in preview and export (design §5.3, `MAX_SOUNDING_SPEED`). */
export const MAX_SOUNDING_SPEED: Speed = 400;

/** The media kind of each media id, for the rules below. */
export type MediaKinds = ReadonlyMap<MediaId, MediaKind>;

export function mediaKinds(media: readonly { id: MediaId; kind: MediaKind }[]): MediaKinds {
  return new Map(media.map((item) => [item.id, item.kind]));
}

/**
 * Whether a clip can change speed and play reversed: video, audio and compound clips. Images, freeze
 * frames, colour and text clips cannot (`setClipSpeed` and `setClipReverse` skip them), and neither
 * can a looping animated sticker, whose mapping ignores speed and direction.
 */
export function isRetimable(source: ClipSource, kinds: MediaKinds): boolean {
  if (source.kind === "compound") return true;
  return source.kind === "media" && source.loopLen == null && isRetimableKind(kinds.get(source.media));
}

/** The speed and direction a clip plays its source with: 1× forward for clips without either. */
export function playbackOf(source: ClipSource): { speed: Speed; reverse: boolean } {
  return source.kind === "media" || source.kind === "compound"
    ? { speed: source.speed, reverse: source.reverse }
    : { speed: NORMAL_SPEED, reverse: false };
}

/** Whether media of `kind` can be retimed: video and audio, not images. */
export function isRetimableKind(kind: MediaKind | undefined): boolean {
  return kind === "video" || kind === "audio";
}

/** A speed as a factor with at most two decimals and no trailing zeros: 200 → "2", 25 → "0.25". */
export function speedFactorText(speed: Speed): string {
  return String(Number((speed / 100).toFixed(2)));
}

/** The badge of a clip with a speed curve: drawn as a small wave instead of a factor. */
export const CURVE_BADGE = Symbol("speed curve");
export type ClipBadge = string | typeof CURVE_BADGE;

const NO_BADGES: readonly ClipBadge[] = [];
const speedBadges = new Map<Speed, string>();

function speedBadge(speed: Speed): string {
  let text = speedBadges.get(speed);
  if (text === undefined) {
    text = t.timeline.badges.speed(speedFactorText(speed));
    speedBadges.set(speed, text);
  }
  return text;
}

/**
 * The badges drawn on a clip: its speed when not 1× ("2×") or the curve sign, a reverse marker, a freeze-frame
 * marker; a compound clip first says how many clips are in it. A plain clip gets one shared empty list, so the draw path allocates nothing for it.
 */
export function clipBadges({
  source,
  speedCurve,
}: {
  source: ClipSource;
  speedCurve?: SpeedCurveView | null;
}): readonly ClipBadge[] {
  if (source.kind === "freeze") return [t.timeline.badges.freeze];
  const { speed, reverse } = playbackOf(source);
  const compound = source.kind === "compound";
  if (!compound && !speedCurve && speed === NORMAL_SPEED && !reverse) return NO_BADGES;
  const badges: ClipBadge[] = [];
  if (compound) badges.push(t.timeline.compound.clips(source.clipCount));
  if (speedCurve) badges.push(CURVE_BADGE);
  else if (speed !== NORMAL_SPEED) badges.push(speedBadge(speed));
  if (reverse) badges.push(t.timeline.badges.reverse);
  return badges;
}

/** What the rules below need of a track. */
export type RetimeTrack = {
  kind: TrackKind;
  clips: readonly { id: ClipId; start: number; duration: number; source: ClipSource }[];
};

/**
 * The clip the freeze-frame action freezes (design §6): the selected clip when exactly one video
 * clip is selected and it is under `at`; otherwise `null`, so Rust picks the main-track clip
 * under `at`. A linked audio clip in the selection does not count.
 */
export function freezeTarget(
  tracks: readonly RetimeTrack[],
  kinds: MediaKinds,
  selected: readonly ClipId[],
  at: number,
): ClipId | null {
  if (selected.length === 0) return null;
  const wanted = new Set(selected);
  const videos = tracks.flatMap((track) =>
    track.kind === "video"
      ? track.clips.filter(
          (clip) =>
            wanted.has(clip.id) && clip.source.kind === "media" && kinds.get(clip.source.media) === "video",
        )
      : [],
  );
  const [only] = videos;
  if (videos.length !== 1 || !only) return null;
  return only.start <= at && at < only.start + only.duration ? only.id : null;
}

/**
 * Whether the freeze-frame action would meet a compound clip, which has no frames of its own to
 * freeze (§4.5): a selected one under `at`, or without a `target` (`freezeTarget`) the main-track
 * one there, which Rust would pick.
 */
export function freezesCompound(
  project: { tracks: readonly (RetimeTrack & { id: string })[]; mainTrack: string },
  selected: readonly ClipId[],
  target: ClipId | null,
  at: number,
): boolean {
  const under = (clip: RetimeTrack["clips"][number]) =>
    clip.source.kind === "compound" && clip.start <= at && at < clip.start + clip.duration;
  if (target !== null) return false;
  return project.tracks.some((track) =>
    track.clips.some((clip) => (track.id === project.mainTrack || selected.includes(clip.id)) && under(clip)),
  );
}

/**
 * What the reverse toggle does with `selected`: `null` when no selected clip can be reversed,
 * otherwise whether they all play reversed already (then the toggle turns reverse off).
 */
export function reverseState(
  tracks: readonly RetimeTrack[],
  kinds: MediaKinds,
  selected: readonly ClipId[],
): { reversed: boolean } | null {
  if (selected.length === 0) return null;
  const wanted = new Set(selected);
  let any = false;
  let all = true;
  for (const track of tracks)
    for (const clip of track.clips) {
      if (!wanted.has(clip.id) || !isRetimable(clip.source, kinds)) continue;
      any = true;
      if (!playbackOf(clip.source).reverse) all = false;
    }
  return any ? { reversed: all } : null;
}
