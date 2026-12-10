import { afterEach, describe, expect, it } from "vitest";

import {
  type MediaFileResult,
  mockCommands,
  type NewClipSource_Deserialize,
  type Placement,
} from "@/bindings";
import { jobResults } from "@/ipc/jobResults";
import { playheadStore } from "@/stores/playheadStore";
import { clearSelection } from "@/stores/selectionStore";

import { addStickerFromDialog } from "./stickerActions";

afterEach(() => {
  clearSelection();
  playheadStore.setState({ time: 0 });
});

const files: MediaFileResult[] = [
  { path: "C:\\stickers\\a.gif", outcome: { kind: "added", media: "m1" } },
  { path: "C:\\stickers\\b.png", outcome: { kind: "alreadyImported", media: "m2" } },
];

describe("addStickerFromDialog (F2.73)", () => {
  it("imports the picked files and places them at the playhead on overlay tracks", async () => {
    const clauses: Placement[] = [];
    const sources: NewClipSource_Deserialize[][] = [];
    mockCommands({
      importMediaDialog: () => {
        jobResults.report({ jobId: "j1", files });
        jobResults.finished({ jobId: "j1", result: { Ok: null } });
        return "j1";
      },
      addClips: (args) => (sources.push(args.sources), clauses.push(args.placement), ["c1", "c2"]),
    });
    playheadStore.setState({ time: 777 });

    expect(await addStickerFromDialog()).toEqual(["m1", "m2"]);
    expect(sources).toEqual([
      [
        { kind: "media", media: "m1" },
        { kind: "media", media: "m2" },
      ],
    ]);
    expect(clauses).toEqual([{ kind: "overlay", at: 777 }]);
  });

  it("does nothing when the dialog is cancelled", async () => {
    const calls: string[] = [];
    mockCommands({
      importMediaDialog: () => null,
      importMedia: () => (calls.push("importMedia"), "j1"),
      addClips: () => (calls.push("addClips"), []),
    });
    expect(await addStickerFromDialog()).toEqual([]);
    expect(calls).toEqual([]);
  });

  it("places nothing when the import failed", async () => {
    const calls: string[] = [];
    mockCommands({
      importMediaDialog: () => {
        jobResults.report({ jobId: "j2", files: [] });
        jobResults.finished({ jobId: "j2", result: { Err: { kind: "io", message: "bad" } } });
        return "j2";
      },
      addClips: () => (calls.push("addClips"), []),
    });
    expect(await addStickerFromDialog()).toEqual([]);
    expect(calls).toEqual([]);
  });
});
