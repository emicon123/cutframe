import { describe, expect, it } from "vitest";

import { textSource } from "@/features/text/testStyle";

import { clipLabel } from "./renderer";

describe("clipLabel (F1.36, F2.02)", () => {
  it("shows a title's first line, so edits show up on the timeline", () => {
    expect(clipLabel({ name: "Your text", source: textSource("\n  Big news \nmore") })).toBe("Big news");
  });

  it("falls back to the name for an empty title and shows other clips' names", () => {
    expect(clipLabel({ name: "Text", source: textSource("") })).toBe("Text");
    expect(clipLabel({ name: "clip.mp4", source: { kind: "color", color: "#000000ff" } })).toBe("clip.mp4");
  });
});
