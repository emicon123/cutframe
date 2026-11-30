import { afterEach, describe, expect, it } from "vitest";

import { mockCommands, type NewClipSource_Deserialize, type Placement } from "@/bindings";
import { t } from "@/i18n";
import { playheadStore } from "@/stores/playheadStore";
import { clearSelection, selectionStore } from "@/stores/selectionStore";

import { addTextAtPlayhead, editTextClip, isTextClip, selectedTextClip } from "./addText";
import { closeTextEditor, textEditStore } from "./textEditStore";
import { textSource } from "./testStyle";

const tracks = [
  { clips: [{ id: "v", source: { kind: "media" } }] },
  {
    clips: [
      { id: "t1", source: textSource("A") },
      { id: "t2", source: textSource("B") },
    ],
  },
];

afterEach(() => {
  closeTextEditor();
  clearSelection();
  playheadStore.setState({ time: 0 });
});

describe("titles in the selection", () => {
  it("finds text clips", () => {
    expect(isTextClip(tracks, "t1")).toBe(true);
    expect(isTextClip(tracks, "v")).toBe(false);
    expect(isTextClip(tracks, "gone")).toBe(false);
  });

  it("is the one selected title, else none", () => {
    expect(selectedTextClip(tracks, ["v", "t2"])).toBe("t2");
    expect(selectedTextClip(tracks, ["t1", "t2"])).toBeNull();
    expect(selectedTextClip(tracks, ["v"])).toBeNull();
  });

  it("opens the editor on titles only", () => {
    expect(editTextClip(tracks, "v")).toBe(false);
    expect(textEditStore.getState().clip).toBeNull();
    expect(editTextClip(tracks, "t1")).toBe(true);
    expect(textEditStore.getState()).toEqual({ clip: "t1", selectAll: false });
  });
});

describe("addTextAtPlayhead (F2.01)", () => {
  it("adds the placeholder at the playhead over the timeline, selects it and opens the editor", async () => {
    const calls: { sources: NewClipSource_Deserialize[]; placement: Placement }[] = [];
    mockCommands({ addClips: (args) => (calls.push(args), ["new"]) });
    playheadStore.setState({ time: 1234 });
    expect(await addTextAtPlayhead()).toBe("new");
    expect(calls).toEqual([
      {
        sources: [{ kind: "text", content: t.text.placeholder, style: null }],
        placement: { kind: "overlay", at: 1234 },
      },
    ]);
    expect(selectionStore.getState().clips).toEqual(["new"]);
    expect(textEditStore.getState()).toEqual({ clip: "new", selectAll: true });
  });

  it("does nothing more when adding fails", async () => {
    mockCommands({
      // Tauri rejects a failed command with the serialized `IpcError` itself, not an `Error`.
      // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- see above
      addClips: () => Promise.reject({ kind: "trackLocked", message: "locked" }),
    });
    expect(await addTextAtPlayhead()).toBeNull();
    expect(textEditStore.getState().clip).toBeNull();
  });
});
