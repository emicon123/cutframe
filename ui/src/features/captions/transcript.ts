/**
 * The transcript view's reading of a caption track (design `speech-tools.md` §7): the words of
 * its captions with their timeline times, selection runs and the word being spoken. Pure functions
 * over the project mirror; Rust decides what a cut removes.
 */
import type { CaptionWord, ClipId, FillerMatch, Time, WordRef } from "@/bindings";

import { type CaptionTrack, pickTrack } from "./captions";

/** What the transcript needs of a caption track. */
export type TranscriptTrack = {
  clips: readonly {
    id: ClipId;
    start: Time;
    source: { kind: string; content?: string; words?: readonly CaptionWord[] };
  }[];
};

export type TranscriptWord = {
  clip: ClipId;
  /** Index into the word timings of `clip`. */
  index: number;
  /** Timeline time. */
  start: Time;
  end: Time;
  text: string;
};

/** A piece of a line: a word with timing, or the text between words. */
export type TranscriptPart = { text: string; timed: boolean };

/** One caption. */
export type TranscriptLine = {
  clip: ClipId;
  parts: TranscriptPart[];
  /** Position in `Transcript.words` of the line's first word; the others follow it. */
  first: number;
  wordCount: number;
};

export type Transcript = {
  lines: TranscriptLine[];
  lineOf: ReadonlyMap<ClipId, TranscriptLine>;
  /** All words with timing, in time order. A *position* below is an index into this list. */
  words: TranscriptWord[];
  /** Equal for transcripts with the same words, so positions mean the same in both. */
  signature: string;
};

/**
 * Turns UTF-8 byte offsets of `text` (Rust strings) into UTF-16 indices (JS strings). An offset
 * past the end is the end; one inside a character is that character's start.
 */
export function utf16Indexer(text: string): (byte: number) => number {
  const indices: number[] = [];
  let index = 0;
  for (const char of text) {
    const code = char.codePointAt(0) ?? 0;
    const bytes = code < 0x80 ? 1 : code < 0x800 ? 2 : code < 0x10000 ? 3 : 4;
    for (let i = 0; i < bytes; i += 1) indices.push(index);
    index += char.length;
  }
  return (byte) => indices[byte] ?? text.length;
}

export function buildTranscript(track: TranscriptTrack): Transcript {
  const lines: TranscriptLine[] = [];
  const words: TranscriptWord[] = [];
  const clips = track.clips
    .filter((clip) => clip.source.kind === "text")
    .toSorted((a, b) => a.start - b.start);
  for (const clip of clips) {
    const content = clip.source.content ?? "";
    const at = utf16Indexer(content);
    const parts: TranscriptPart[] = [];
    const first = words.length;
    let cursor = 0;
    for (const [index, word] of (clip.source.words ?? []).entries()) {
      const from = at(word.byteStart);
      const to = at(word.byteEnd);
      if (from > cursor) parts.push({ text: content.slice(cursor, from), timed: false });
      const text = content.slice(from, to);
      parts.push({ text, timed: true });
      words.push({ clip: clip.id, index, start: clip.start + word.start, end: clip.start + word.end, text });
      cursor = to;
    }
    if (cursor < content.length) parts.push({ text: content.slice(cursor), timed: false });
    lines.push({ clip: clip.id, parts, first, wordCount: words.length - first });
  }
  const signature = JSON.stringify(lines.map((line) => [line.clip, line.parts.map((part) => part.text)]));
  return { lines, lineOf: new Map(lines.map((line) => [line.clip, line])), words, signature };
}

const hasWords = (track: TranscriptTrack): boolean =>
  track.clips.some((clip) => (clip.source.words?.length ?? 0) > 0);

/**
 * The caption track the transcript shows: `preferred` while it exists, else the topmost one with
 * word timings, else the topmost one.
 */
export function pickTranscriptTrack<T extends CaptionTrack & TranscriptTrack>(
  tracks: readonly T[],
  preferred: string | null,
): T | null {
  if (tracks.some((track) => track.id === preferred)) return pickTrack(tracks, preferred);
  return tracks.find(hasWords) ?? pickTrack(tracks, null);
}

/** A run of selected words: positions, `anchor` where it began and `head` where it was extended to. */
export type WordSelection = { anchor: number; head: number };

/** First and last position of a selection. */
export function selectionBounds({ anchor, head }: WordSelection): [number, number] {
  return anchor < head ? [anchor, head] : [head, anchor];
}

/** `selection` with its head moved by `by` words, kept inside the transcript. */
export function extendSelection(selection: WordSelection, by: number, wordCount: number): WordSelection {
  return { ...selection, head: Math.max(0, Math.min(wordCount - 1, selection.head + by)) };
}

/** What `cutWords` takes for a selection. */
export function selectedRefs(transcript: Transcript, selection: WordSelection): WordRef[] {
  const [from, to] = selectionBounds(selection);
  return transcript.words.slice(from, to + 1).map(({ clip, index }) => ({ clip, index }));
}

/** Position of the word spoken at `time`, `null` between words. */
export function wordAt(words: readonly TranscriptWord[], time: Time): number | null {
  let lo = 0;
  let hi = words.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if ((words[mid]?.start ?? Infinity) <= time) lo = mid + 1;
    else hi = mid;
  }
  const word = words[lo - 1];
  return word && time < word.end ? lo - 1 : null;
}

/** Position of the word `ref` names, `null` when there is none. */
export function positionOf(transcript: Transcript, { clip, index }: WordRef): number | null {
  const line = transcript.lineOf.get(clip);
  return line && index < line.wordCount ? line.first + index : null;
}

/**
 * Whether `match` still names the words it was found in: Rust's answer can be older than the
 * transcript shown, and its refs would then cut other words.
 */
export function matchFits(transcript: Transcript, match: FillerMatch): boolean {
  const words = match.words.map((ref) => transcript.words[positionOf(transcript, ref) ?? -1]);
  return words[0]?.start === match.start && words.map((word) => word?.text).join(" ") === match.text;
}

/** Up to `count` words on each side of `match`, to show it in its context. */
export function matchContext(
  transcript: Transcript,
  match: Pick<FillerMatch, "words">,
  count = 4,
): { before: string; after: string } {
  const [first] = match.words;
  const at = first ? positionOf(transcript, first) : null;
  if (at === null) return { before: "", after: "" };
  const join = (from: number, to: number) =>
    transcript.words
      .slice(Math.max(0, from), to)
      .map((word) => word.text)
      .join(" ");
  const end = at + match.words.length;
  return { before: join(at - count, at), after: join(end, end + count) };
}
