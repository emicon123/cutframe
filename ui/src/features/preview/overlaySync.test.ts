import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  events,
  mockCommands,
  type PreviewLayout_Serialize,
  type PreviewOverlay_Deserialize,
} from "@/bindings";
import {
  disarmTracking,
  setTrackingDraft,
  armTracking,
  useTrackingStore,
} from "@/features/tracking/objectTracking";
import { selectionStore, setSelection } from "@/stores/selectionStore";

import { EMPTY_LAYOUT } from "./manipulate";
import { setPreviewGuides, startPreviewSync } from "./overlaySync";
import { usePreviewStore } from "./previewStore";

let frames: FrameRequestCallback[];
const nextFrame = () => {
  const due = frames;
  frames = [];
  for (const callback of due) callback(0);
};

let sent: PreviewOverlay_Deserialize[];
let stop: () => void;

const layer = (clip: string) => ({
  clip,
  corners: [
    { x: 0, y: 0 },
    { x: 10, y: 0 },
    { x: 10, y: 10 },
    { x: 0, y: 10 },
  ] as PreviewLayout_Serialize["layers"][number]["corners"],
  pivot: { x: 5, y: 5 },
  locked: false,
});

const initial: PreviewLayout_Serialize = {
  canvasRect: { x: 0, y: 0, width: 100, height: 50 },
  layers: [layer("a")],
  handles: null,
  mask: null,
  region: null,
};

beforeEach(() => {
  sent = [];
  frames = [];
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => frames.push(callback));
  vi.stubGlobal("cancelAnimationFrame", () => undefined);
  vi.stubGlobal("devicePixelRatio", 1.5);
  mockCommands({
    setPreviewOverlay: ({ overlay }) => {
      sent.push(overlay);
    },
    getPreviewLayout: () => initial,
  });
  selectionStore.setState({ clips: ["a"], gap: null });
  stop = startPreviewSync();
});

afterEach(() => {
  stop();
  vi.unstubAllGlobals();
  usePreviewStore.setState({ layout: EMPTY_LAYOUT });
  selectionStore.setState({ clips: [], gap: null });
  useTrackingStore.setState({ drawing: null, draft: null, job: null, selected: null });
});

describe("preview overlay sync", () => {
  it("sends the overlay at start-up and fills the layout from getPreviewLayout", async () => {
    await vi.waitFor(() =>
      expect(usePreviewStore.getState().layout.layers.map((l) => l.clip)).toEqual(["a"]),
    );
    expect(sent).toEqual([
      {
        selected: ["a"],
        guides: [],
        pixelRatio: 1.5,
        canvasGuides: { safeAreas: false, thirds: false, center: false, socialUi: false },
        mask: null,
        region: null,
      },
    ]);
  });

  it("follows previewLayout events", async () => {
    await vi.waitFor(() => expect(usePreviewStore.getState().layout.layers).toHaveLength(1));
    await events.previewLayout.emit({ ...initial, layers: [layer("a"), layer("b")] });
    await vi.waitFor(() =>
      expect(usePreviewStore.getState().layout.layers.map((l) => l.clip)).toEqual(["a", "b"]),
    );
  });

  it("sends on every selection change, and not for the same selection", async () => {
    await vi.waitFor(() => expect(sent).toHaveLength(1));
    setSelection(["a", "b"]);
    setSelection(["a", "b"]);
    await vi.waitFor(() => expect(sent).toHaveLength(2));
    expect(sent[1]?.selected).toEqual(["a", "b"]);
  });

  it("coalesces guide changes to one send per animation frame, with the latest guides", async () => {
    await vi.waitFor(() => expect(sent).toHaveLength(1));
    setPreviewGuides([{ axis: "vertical", x: 10 }]);
    setPreviewGuides([{ axis: "vertical", x: 20 }]);
    expect(frames).toHaveLength(1);
    nextFrame();
    await vi.waitFor(() => expect(sent).toHaveLength(2));
    expect(sent[1]?.guides).toEqual([{ axis: "vertical", x: 20 }]);
    // Unchanged guides schedule nothing.
    setPreviewGuides([{ axis: "vertical", x: 20 }]);
    expect(frames).toHaveLength(0);
    setPreviewGuides([]);
    nextFrame();
    await vi.waitFor(() => expect(sent).toHaveLength(3));
    expect(sent[2]?.guides).toEqual([]);
  });

  it("sends again when devicePixelRatio changes", async () => {
    await vi.waitFor(() => expect(sent).toHaveLength(1));
    window.dispatchEvent(new Event("resize"));
    vi.stubGlobal("devicePixelRatio", 2);
    window.dispatchEvent(new Event("resize"));
    await vi.waitFor(() => expect(sent).toHaveLength(2));
    expect(sent[1]?.pixelRatio).toBe(2);
  });

  it("sends the tracking box: the armed clip, then the box being drawn once per frame (task 0766)", async () => {
    await vi.waitFor(() => expect(sent).toHaveLength(1));
    armTracking("a");
    nextFrame();
    await vi.waitFor(() => expect(sent).toHaveLength(2));
    expect(sent[1]?.region).toEqual({ clip: "a", draft: null, tracked: null });
    const box = (x: number) => ({ center: { x, y: 0.5 }, size: { x: 0.1, y: 0.1 } });
    setTrackingDraft(box(0.3));
    setTrackingDraft(box(0.4));
    expect(frames).toHaveLength(1);
    nextFrame();
    await vi.waitFor(() => expect(sent).toHaveLength(3));
    expect(sent[2]?.region).toEqual({ clip: "a", draft: box(0.4), tracked: null });
    disarmTracking();
    nextFrame();
    await vi.waitFor(() => expect(sent).toHaveLength(4));
    expect(sent[3]?.region).toBeNull();
  });
});
