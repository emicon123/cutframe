import { afterEach, describe, expect, it } from "vitest";

import { mockCommands, type NewClipSource_Deserialize, type Placement } from "@/bindings";
import { playheadStore } from "@/stores/playheadStore";
import { clearSelection, selectionStore } from "@/stores/selectionStore";

import { addShape } from "./shapeActions";
import { SHAPE_DEFAULT_SIZES } from "./shapeStyle";

afterEach(() => {
  clearSelection();
  playheadStore.setState({ time: 0 });
});

describe("addShape (F2.75)", () => {
  it("adds a default shape of the kind at the playhead on an overlay track", async () => {
    const calls: { sources: NewClipSource_Deserialize[]; placement: Placement }[] = [];
    mockCommands({ addClips: (args) => (calls.push(args), ["new"]) });
    playheadStore.setState({ time: 4321 });

    expect(await addShape("ellipse")).toBe("new");
    expect(calls).toEqual([
      {
        sources: [
          {
            kind: "shape",
            style: {
              kind: "ellipse",
              size: SHAPE_DEFAULT_SIZES.ellipse,
              cornerRadius: 0,
              fill: "#ffffffff",
              stroke: null,
            },
          },
        ],
        placement: { kind: "overlay", at: 4321 },
      },
    ]);
    expect(selectionStore.getState().clips).toEqual(["new"]);
  });

  it("selects nothing when adding fails", async () => {
    mockCommands({
      // Tauri rejects a failed command with the serialized `IpcError` itself, not an `Error`.
      // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- see above
      addClips: () => Promise.reject({ kind: "trackLocked", message: "locked" }),
    });
    expect(await addShape("line")).toBeNull();
    expect(selectionStore.getState().clips).toEqual([]);
  });
});
