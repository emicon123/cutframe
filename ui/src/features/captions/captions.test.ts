import { describe, expect, it } from "vitest";

import {
  burnInSummary,
  canSplitAt,
  type CaptionClip,
  captionRows,
  type CaptionTrack,
  defaultMaxChars,
  mergeForSelection,
  mergeTargets,
  pickTrack,
  positionY,
  styleTargets,
  trackPositionY,
  utf8Offset,
} from "./captions";

const caption = (id: string, start: number, content = id, words = 0): CaptionClip => ({
  id,
  start,
  duration: 10,
  source: { kind: "text", content, words: Array.from({ length: words }) },
  visual: { position: { value: { x: 0, y: 0.38 } } },
});

const track = (
  id: string,
  kind: CaptionTrack["kind"],
  clips: CaptionClip[],
  flags: Partial<Pick<CaptionTrack, "hidden" | "locked">> = {},
): CaptionTrack => ({ id, kind, hidden: false, locked: false, clips, ...flags });

describe("utf8Offset", () => {
  it("counts UTF-8 bytes of Polish letters (two bytes each)", () => {
    expect(utf8Offset("Zażółć gęślą", 0)).toBe(0);
    expect(utf8Offset("Zażółć gęślą", 2)).toBe(2);
    expect(utf8Offset("Zażółć gęślą", 6)).toBe(10);
    expect(utf8Offset("Zażółć gęślą", 7)).toBe(11);
  });

  it("counts an emoji as four bytes and never splits its surrogate pair", () => {
    const text = "a😀b";
    expect(utf8Offset(text, 3)).toBe(5);
    expect(utf8Offset(text, 2)).toBe(1);
  });

  it("clamps the index to the text", () => {
    expect(utf8Offset("ab", -1)).toBe(0);
    expect(utf8Offset("ab", 9)).toBe(2);
  });
});

describe("canSplitAt", () => {
  it("needs text on both sides of the caret", () => {
    expect(canSplitAt("Hello world", 5)).toBe(true);
    expect(canSplitAt("Hello world", 0)).toBe(false);
    expect(canSplitAt("Hello world", 11)).toBe(false);
    expect(canSplitAt("Hello ", 5)).toBe(false);
  });
});

describe("captionRows", () => {
  it("lists the text clips in time order, numbered from 1, with their word timings", () => {
    const rows = captionRows(track("c", "caption", [caption("b", 20, "Two", 2), caption("a", 0, "One")]));
    expect(rows).toEqual([
      { id: "a", number: 1, start: 0, end: 10, text: "One", timed: false },
      { id: "b", number: 2, start: 20, end: 30, text: "Two", timed: true },
    ]);
  });
});

describe("mergeTargets", () => {
  const rows = captionRows(track("c", "caption", [caption("a", 0), caption("b", 10), caption("c", 30)]));

  it("merges one selected row with the next", () => {
    expect(mergeTargets(rows, ["a"])).toEqual(["a", "b"]);
    expect(mergeTargets(rows, ["b"])).toEqual(["b", "c"]);
  });

  it("cannot merge the last row alone", () => {
    expect(mergeTargets(rows, ["c"])).toBeNull();
  });

  it("merges consecutive selected rows in time order, gaps allowed", () => {
    expect(mergeTargets(rows, ["c", "a", "b"])).toEqual(["a", "b", "c"]);
  });

  it("refuses rows that are not consecutive", () => {
    expect(mergeTargets(rows, ["a", "c"])).toBeNull();
  });

  it("ignores ids of other tracks", () => {
    expect(mergeTargets(rows, ["x"])).toBeNull();
  });
});

describe("mergeForSelection", () => {
  it("merges on the first selected clip's caption track, not on a locked one or a title", () => {
    const tracks = [
      track("t", "text", [caption("title", 0)]),
      track("c", "caption", [caption("a", 0), caption("b", 10)]),
      track("l", "caption", [caption("x", 0), caption("y", 10)], { locked: true }),
    ];
    expect(mergeForSelection(tracks, ["a"])).toEqual(["a", "b"]);
    expect(mergeForSelection(tracks, ["x"])).toBeNull();
    expect(mergeForSelection(tracks, ["title"])).toBeNull();
    expect(mergeForSelection(tracks, [])).toBeNull();
  });
});

describe("styleTargets", () => {
  const captions = track("c", "caption", [caption("a", 0), caption("b", 10)]);
  const titles = track("t", "text", [caption("title", 0), caption("other", 20)]);

  it("sends every caption of the track while Apply to all is on (F3.03)", () => {
    expect(styleTargets([{ clip: { id: "a" }, track: captions }], true)).toEqual(["a", "b"]);
  });

  it("sends only the edited clips while it is off, and always for titles", () => {
    expect(styleTargets([{ clip: { id: "a" }, track: captions }], false)).toEqual(["a"]);
    expect(styleTargets([{ clip: { id: "title" }, track: titles }], true)).toEqual(["title"]);
  });

  it("lists each clip once", () => {
    const items = [
      { clip: { id: "a" }, track: captions },
      { clip: { id: "b" }, track: captions },
    ];
    expect(styleTargets(items, true)).toEqual(["a", "b"]);
  });
});

describe("pickTrack", () => {
  const tracks = [track("v", "video", []), track("c1", "caption", []), track("c2", "caption", [])];

  it("keeps the preferred caption track, else takes the topmost", () => {
    expect(pickTrack(tracks, "c2")?.id).toBe("c2");
    expect(pickTrack(tracks, "gone")?.id).toBe("c1");
    expect(pickTrack(tracks, "v")?.id).toBe("c1");
    expect(pickTrack([track("v", "video", [])], null)).toBeNull();
  });
});

describe("burnInSummary (F3.06)", () => {
  it("counts visible caption tracks as burned in and hidden ones apart; empty tracks do not count", () => {
    expect(
      burnInSummary([
        track("a", "caption", [caption("x", 0)]),
        track("b", "caption", [caption("y", 0)], { hidden: true }),
        track("c", "caption", []),
        track("t", "text", [caption("z", 0)]),
      ]),
    ).toEqual({ burned: 1, hidden: 1 });
  });
});

describe("transcription defaults", () => {
  const landscape = { width: 1920, height: 1080 };
  const vertical = { width: 1080, height: 1920 };

  it("uses shorter lines on a vertical canvas", () => {
    expect(defaultMaxChars(landscape)).toBe(32);
    expect(defaultMaxChars(vertical)).toBe(20);
  });

  it("places captions in canvas heights from the centre, inside -0.5..=0.5", () => {
    for (const settings of [landscape, vertical]) {
      expect(positionY("middle", settings)).toBe(0);
      expect(positionY("top", settings)).toBeLessThan(0);
      expect(positionY("bottom", settings)).toBeGreaterThan(0);
      expect(Math.abs(positionY("bottom", settings))).toBeLessThanOrEqual(0.5);
    }
    expect(positionY("bottom", vertical)).toBeLessThan(positionY("bottom", landscape));
  });

  it("reads a track's position from its first caption", () => {
    expect(trackPositionY(track("c", "caption", [caption("a", 0)]))).toBe(0.38);
    expect(trackPositionY(track("c", "caption", []))).toBe(0);
  });
});
