import { describe, expect, it } from "vitest";

import { ACTIONS } from "@/features/editor/actions";

import { contextMenuItems, splitLayoutsFor } from "./menus";

describe("contextMenuItems", () => {
  it("lists the clip edits, link, detach and replace for a clip", () => {
    const items = contextMenuItems("clip");
    for (const id of [
      "split",
      "delete",
      "ripple-delete",
      "copy",
      "cut",
      "duplicate",
      "group",
      "ungroup",
      "combine",
      "uncombine",
      "open-compound",
      "link-toggle",
      "detach-audio",
      "sync-by-audio",
      "freeze-frame",
      "reverse",
    ])
      expect(items).toContain(id);
    expect(items).toContain("replace-media");
    expect(items).toContain("rename-clip");
    expect(items).toContain("read-aloud");
    expect(items).toContain("beats");
    expect(items).toContain("auto-reframe");
    expect(items).toContain("scene-cuts");
    expect(items).toContain("auto-highlights");
    expect(items).toContain("remove-object");
    expect(items).toContain("upscale");
    expect(items).toContain("copy-attributes");
    expect(items).toContain("paste-attributes");
  });

  it("offers paste on an empty lane, without clip-only entries", () => {
    const items = contextMenuItems("lane");
    expect(items).toContain("paste");
    expect(items).not.toContain("replace-media");
    expect(items).not.toContain("read-aloud");
    expect(items).not.toContain("beats");
    expect(items).not.toContain("delete");
  });

  it("offers the render cache commands on an empty lane only", () => {
    expect(contextMenuItems("lane").slice(-2)).toEqual(["render-preview", "clear-preview"]);
    expect(contextMenuItems("clip")).not.toContain("render-preview");
  });

  it("names only registered actions", () => {
    const ids = new Set<string>(ACTIONS.map((a) => a.id));
    for (const entry of [...contextMenuItems("clip"), ...contextMenuItems("lane")])
      if (
        ![
          "-",
          "rename-clip",
          "read-aloud",
          "beats",
          "auto-reframe",
          "scene-cuts",
          "auto-highlights",
          "remove-object",
          "upscale",
          "split-screen",
          "render-preview",
          "clear-preview",
        ].includes(entry)
      )
        expect(ids.has(entry)).toBe(true);
  });

  it("offers split-screen layouts for two to four clips (F2.69)", () => {
    expect(contextMenuItems("clip")).toContain("split-screen");
    expect(splitLayoutsFor(1)).toEqual([]);
    expect(splitLayoutsFor(2)).toEqual(["sideBySide", "topBottom"]);
    expect(splitLayoutsFor(3)).toEqual(["threeColumns", "oneTwo"]);
    expect(splitLayoutsFor(4)).toEqual(["grid"]);
  });
});
