import { describe, expect, it } from "vitest";

import type { SpeechTrack } from "@/bindings";

import { resolveScope } from "./speechScope";
import { karaokeCaption } from "./testCaptions";
import {
  buildTranscript,
  extendSelection,
  matchContext,
  matchFits,
  pickTranscriptTrack,
  selectedRefs,
  selectionBounds,
  utf16Indexer,
  wordAt,
} from "./transcript";

const track = {
  clips: [
    karaokeCaption("b", 100, [["Druga", 0, 10], " ", ["linia.", 20, 30]]),
    karaokeCaption("a", 0, [["Zażółć", 0, 10], " ", ["🎬", 10, 20], " (szum) ", ["jaźń", 40, 50]]),
  ],
};

describe("utf16Indexer", () => {
  it("maps UTF-8 bytes over Polish letters and emoji", () => {
    const at = utf16Indexer("ą🎬x");
    expect([0, 2, 6, 7].map(at)).toEqual([0, 1, 3, 4]);
  });

  it("clamps an offset past the end and inside a character", () => {
    const at = utf16Indexer("ą");
    expect(at(99)).toBe(1);
    expect(at(1)).toBe(0);
  });
});

describe("buildTranscript", () => {
  const transcript = buildTranscript(track);

  it("lists the words of all captions in time order with timeline times", () => {
    expect(transcript.words).toEqual([
      { clip: "a", index: 0, start: 0, end: 10, text: "Zażółć" },
      { clip: "a", index: 1, start: 10, end: 20, text: "🎬" },
      { clip: "a", index: 2, start: 40, end: 50, text: "jaźń" },
      { clip: "b", index: 0, start: 100, end: 110, text: "Druga" },
      { clip: "b", index: 1, start: 120, end: 130, text: "linia." },
    ]);
    expect(transcript.lines.map((line) => [line.clip, line.first, line.wordCount])).toEqual([
      ["a", 0, 3],
      ["b", 3, 2],
    ]);
  });

  it("keeps the text between words as untimed parts", () => {
    expect(transcript.lines[0]?.parts.map((part) => [part.text, part.timed])).toEqual([
      ["Zażółć", true],
      [" ", false],
      ["🎬", true],
      [" (szum) ", false],
      ["jaźń", true],
    ]);
  });

  it("has a signature that changes with the words only", () => {
    expect(buildTranscript(track).signature).toBe(transcript.signature);
    expect(buildTranscript({ clips: track.clips.slice(1) }).signature).not.toBe(transcript.signature);
  });

  it("finds the word spoken at a time, none in a pause", () => {
    const at = (time: number) => wordAt(transcript.words, time);
    expect([0, 9, 10, 25, 45, 50, 125, 500].map(at)).toEqual([0, 0, 1, null, 2, null, 4, null]);
    expect(wordAt([], 0)).toBeNull();
  });

  it("turns a selection made backwards over a line break into word refs", () => {
    const selection = { anchor: 3, head: 2 };
    expect(selectionBounds(selection)).toEqual([2, 3]);
    expect(selectedRefs(transcript, selection)).toEqual([
      { clip: "a", index: 2 },
      { clip: "b", index: 0 },
    ]);
  });
});

describe("matchContext", () => {
  const transcript = buildTranscript(track);

  it("gives the words around a match, across lines", () => {
    const words = [{ clip: "a", index: 2 }];
    expect(matchContext(transcript, { words }, 2)).toEqual({ before: "Zażółć 🎬", after: "Druga linia." });
    expect(matchContext(transcript, { words: [{ clip: "a", index: 0 }] }, 1)).toEqual({
      before: "",
      after: "🎬",
    });
  });

  it("is empty for a word that is gone", () => {
    expect(matchContext(transcript, { words: [{ clip: "x", index: 0 }] })).toEqual({ before: "", after: "" });
  });
});

describe("matchFits", () => {
  const transcript = buildTranscript(track);
  const match = (index: number, text: string, start: number) => ({
    words: [
      { clip: "b", index },
      { clip: "b", index: index + 1 },
    ],
    text,
    start,
    end: 130,
    tier: "phrase" as const,
  });

  it("accepts a match of the shown transcript and drops one that names other words now", () => {
    expect(matchFits(transcript, match(0, "Druga linia.", 100))).toBe(true);
    expect(matchFits(transcript, match(0, "Druga linia.", 90))).toBe(false);
    expect(matchFits(transcript, match(0, "Inna linia.", 100))).toBe(false);
    expect(matchFits(transcript, match(1, "linia.", 120))).toBe(false);
  });
});

describe("extendSelection", () => {
  it("moves the head and stops at both ends", () => {
    expect(extendSelection({ anchor: 1, head: 1 }, 1, 3)).toEqual({ anchor: 1, head: 2 });
    expect(extendSelection({ anchor: 1, head: 2 }, 1, 3)).toEqual({ anchor: 1, head: 2 });
    expect(extendSelection({ anchor: 1, head: 0 }, -1, 3)).toEqual({ anchor: 1, head: 0 });
  });
});

describe("pickTranscriptTrack", () => {
  const base = { kind: "caption" as const, hidden: false, locked: false };
  const plain = { ...base, id: "plain", clips: [{ ...karaokeCaption("p", 0, ["Bez czasów"]), duration: 1 }] };
  const timed = { ...base, id: "timed", clips: track.clips.map((clip) => ({ ...clip, duration: 1 })) };

  it("prefers the chosen track, else the first with word timings, else the topmost", () => {
    expect(pickTranscriptTrack([plain, timed], "plain")?.id).toBe("plain");
    expect(pickTranscriptTrack([plain, timed], null)?.id).toBe("timed");
    expect(pickTranscriptTrack([plain], "gone")?.id).toBe("plain");
    expect(pickTranscriptTrack([], null)).toBeNull();
  });
});

describe("resolveScope", () => {
  const tracks: SpeechTrack[] = [
    { track: "voice", forcesMain: false, isDefault: false },
    { track: "main", forcesMain: true, isDefault: true },
  ];

  it("takes the default track and always cuts the main track with it when they are linked", () => {
    expect(resolveScope(tracks, null, false)).toEqual({ track: "main", cutMain: true, forced: true });
    expect(resolveScope(tracks, "gone", false)?.track).toBe("main");
  });

  it("leaves the picture to the user for a separate track", () => {
    expect(resolveScope(tracks, "voice", false)).toEqual({ track: "voice", cutMain: false, forced: false });
    expect(resolveScope(tracks, "voice", true)?.cutMain).toBe(true);
  });

  it("is null without speech", () => {
    expect(resolveScope([], null, true)).toBeNull();
  });
});
