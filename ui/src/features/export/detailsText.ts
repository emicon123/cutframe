/** Reading what the user types into the YouTube texts (F4.20); Rust tidies and checks the values. */
import type { Chapter, ChapterView } from "@/bindings";
import { FLICKS_PER_SECOND, secondsToFlicks } from "@/lib/time";

/** `#a, b #c` → `["a", "b", "c"]`. */
export function parseHashtags(text: string): string[] {
  return text.split(/[\s,#]+/).filter((tag) => tag !== "");
}

export function hashtagsText(hashtags: readonly string[]): string {
  return hashtags.map((tag) => `#${tag}`).join(" ");
}

export function chaptersText(chapters: readonly ChapterView[]): string {
  return chapters.map((chapter) => `${chapter.timestamp} ${chapter.title}`).join("\n");
}

export type ParsedChapters = { chapters: Chapter[] } | { problem: "format" | "sameTime"; line: number };

/**
 * One chapter per line, as in a YouTube description: `01:30 The trail` or `1:01:30 - The top`. Empty
 * lines are skipped. A line in a second that one of `stored` starts in keeps its exact start.
 */
export function parseChapters(text: string, stored: readonly ChapterView[]): ParsedChapters {
  const starts = new Map(stored.map((c) => [Math.floor(c.start / FLICKS_PER_SECOND), c.start]));
  const seen = new Set<number>();
  const chapters: Chapter[] = [];
  for (const [index, raw] of text.split("\n").entries()) {
    const line = raw.trim();
    if (line === "") continue;
    const match = /^(?:(\d{1,3}):)?(\d{1,3}):(\d{2})\s+(?:[-–—]\s+)?(\S.*)$/.exec(line);
    const [hours, minutes, seconds] = [match?.[1], match?.[2], match?.[3]].map((n) => Number(n ?? 0)) as [
      number,
      number,
      number,
    ];
    if (!match || seconds > 59 || (match[1] !== undefined && minutes > 59))
      return { problem: "format", line: index + 1 };
    const second = (hours * 60 + minutes) * 60 + seconds;
    if (seen.has(second)) return { problem: "sameTime", line: index + 1 };
    seen.add(second);
    chapters.push({ start: starts.get(second) ?? secondsToFlicks(second), title: match[4] ?? "" });
  }
  return { chapters };
}
