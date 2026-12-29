import { describe, expect, it } from "vitest";

import { S } from "@/features/inspector/testProject";

import { chaptersText, hashtagsText, parseChapters, parseHashtags } from "./detailsText";

describe("hashtags", () => {
  it("reads them however they are separated", () => {
    expect(parseHashtags(" #góry, tatry  #a#b\n")).toEqual(["góry", "tatry", "a", "b"]);
    expect(parseHashtags(" # ")).toEqual([]);
    expect(hashtagsText(["góry", "tatry"])).toBe("#góry #tatry");
  });
});

describe("chapters", () => {
  it("reads a YouTube chapter list", () => {
    expect(parseChapters("0:00 Start\n\n 01:30 - Szlak \n1:02:05 Szczyt 2\n75:00 – Zejście", [])).toEqual({
      chapters: [
        { start: 0, title: "Start" },
        { start: 90 * S, title: "Szlak" },
        { start: 3725 * S, title: "Szczyt 2" },
        { start: 4500 * S, title: "Zejście" },
      ],
    });
    expect(parseChapters(" \n", [])).toEqual({ chapters: [] });
  });

  it("keeps the exact start of a chapter whose second is unchanged", () => {
    const stored = [{ start: 12.5 * S, timestamp: "00:12", title: "Szlak" }];
    expect(chaptersText(stored)).toBe("00:12 Szlak");
    expect(parseChapters("00:12 Las", stored)).toEqual({ chapters: [{ start: 12.5 * S, title: "Las" }] });
    expect(parseChapters("00:13 Las", stored)).toEqual({ chapters: [{ start: 13 * S, title: "Las" }] });
  });

  it("names the line it cannot read", () => {
    for (const bad of ["Szlak", "01:30", "1:75 Szlak", "1:60:00 Szlak", "90 Szlak"])
      expect(parseChapters(`00:00 Start\n${bad}`, []), bad).toEqual({ problem: "format", line: 2 });
    expect(parseChapters("00:00 Start\n\n0:00 Szlak", [])).toEqual({ problem: "sameTime", line: 3 });
  });
});
