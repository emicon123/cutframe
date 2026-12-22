/**
 * Finds the clips of a track that touch a time span without looking at all of them, for the draw
 * path and hit-testing of long timelines (F3.49, `docs/design/performance.md` §5).
 */

type Span = { start: number; duration: number };

/** Whether both the starts and the ends of a clip list never go back, per list. */
const orderedLists = new WeakMap<readonly Span[], boolean>();

/**
 * Rust keeps the clips of a track sorted by start and free of overlaps (`validate.rs`), which the
 * binary search needs. Checked once per list, since a list from Rust is never changed in place.
 */
function isOrdered(clips: readonly Span[]): boolean {
  let ordered = orderedLists.get(clips);
  if (ordered === undefined) {
    ordered = clips.every((clip, i) => {
      const previous = clips[i - 1];
      return (
        !previous ||
        (previous.start <= clip.start && previous.start + previous.duration <= clip.start + clip.duration)
      );
    });
    orderedLists.set(clips, ordered);
  }
  return ordered;
}

/** The first index whose clip matches; `matches` must be false up to some clip and true from it on. */
function firstIndex(clips: readonly Span[], matches: (clip: Span) => boolean): number {
  let lo = 0;
  let hi = clips.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    const clip = clips[mid];
    if (clip && !matches(clip)) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

/**
 * The index range `[first, end)` of the clips that touch the times `from..=to`. It covers every
 * such clip; a list that is not in order gets its whole range, so callers still test each clip.
 */
export function clipRange(clips: readonly Span[], from: number, to: number): { first: number; end: number } {
  if (!isOrdered(clips)) return { first: 0, end: clips.length };
  return {
    first: firstIndex(clips, (clip) => clip.start + clip.duration >= from),
    end: firstIndex(clips, (clip) => clip.start > to),
  };
}
