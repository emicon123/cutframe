import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type IpcError, mockCommands } from "@/bindings";
import { FLICKS_PER_SECOND } from "@/lib/time";
import { playheadStore } from "@/stores/playheadStore";
import { type ProjectState, useProjectStore } from "@/stores/projectStore";
import { selectionStore } from "@/stores/selectionStore";
import { useUiStore } from "@/stores/uiStore";

import { TRACK_HEIGHT, trackTop } from "./geometry";
import { attachPointerInteraction, type PointerOverlay } from "./pointer";
import { volumeSpan, volumeY } from "./volumeLine";

const S = FLICKS_PER_SECOND;
// 1 px = 1/100 s = one frame at 100 fps.
const viewport = { scroll: 0, flicksPerPixel: S / 100 };
const mid = (index: number) => trackTop(index) + TRACK_HEIGHT / 2;

const project = {
  revision: 1,
  project: {
    mainTrack: "main",
    markers: [],
    settings: { frameRate: { num: 100, den: 1 } },
    tracks: [
      {
        id: "main",
        kind: "video",
        locked: false,
        clips: [
          { id: "m1", start: 0, duration: 2 * S, link: null },
          { id: "m2", start: 2 * S, duration: 3 * S, link: null },
        ],
      },
      { id: "locked", kind: "audio", locked: true, clips: [{ id: "a1", start: 0, duration: S, link: null }] },
    ],
  },
} as unknown as ProjectState;

let frames: FrameRequestCallback[];
const nextFrame = () => {
  const due = frames;
  frames = [];
  for (const callback of due) callback(0);
};

let log: string[];
let canvas: HTMLCanvasElement;
let overlay: PointerOverlay;
let detach: () => void;

const pointer = (type: string, x: number, y: number, init: PointerEventInit = {}) =>
  canvas.dispatchEvent(new PointerEvent(type, { pointerId: 1, clientX: x, clientY: y, button: 0, ...init }));

const overlap: IpcError = { kind: "overlap", message: "occupied" };

beforeEach(() => {
  log = [];
  frames = [];
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => frames.push(callback));
  vi.stubGlobal("cancelAnimationFrame", () => undefined);
  mockCommands({
    moveClips: ({ clips, anchor, start, track, phase }) => {
      log.push(`${phase} move ${clips.join(",")} ${anchor} ${start / S} ${JSON.stringify(track)}`);
      return null;
    },
    setTransitionDuration: ({ clip, duration, phase }) => {
      log.push(`${phase} transition ${clip} ${duration / S}`);
      return null;
    },
    trimClip: ({ clip, edge, time, phase }) => {
      log.push(`${phase} trim ${clip} ${edge} ${time / S}`);
      return null;
    },
    setClipProperty: ({ clips, value, at, phase }) => {
      log.push(`${phase} ${value.property} ${clips.join(",")} ${JSON.stringify(value.value)} ${at}`);
      return null;
    },
    cancelGesture: () => {
      log.push("cancel");
      return null;
    },
    setVolumeKeyframe: ({ clip, key, time, value, phase }) => {
      log.push(`${phase} point ${clip} ${key / S} ${time / S} ${value}`);
      return null;
    },
    toggleKeyframe: ({ targets, at }) => {
      log.push(`toggle ${targets.map((target) => target.clip).join(",")} ${at / S}`);
      return null;
    },
    seek: ({ time, mode }) => {
      log.push(`seek ${mode} ${time / S}`);
      return log.length;
    },
  });
  useProjectStore.setState({ state: project });
  useUiStore.setState({ snapping: true });
  playheadStore.setState({ time: 0 });
  selectionStore.setState({ clips: [], gap: null });

  canvas = document.createElement("canvas");
  let captured = false;
  canvas.setPointerCapture = () => (captured = true);
  canvas.releasePointerCapture = () => (captured = false);
  canvas.hasPointerCapture = () => captured;
  overlay = { marquee: null, snapLine: null, readout: null };
  detach = attachPointerInteraction(canvas, {
    viewport: () => viewport,
    overlay,
    requestDraw: () => undefined,
  });
});

afterEach(() => {
  detach();
  vi.unstubAllGlobals();
  useProjectStore.setState({ state: null });
});

describe("timeline pointer", () => {
  it("selects on click without sending a gesture", async () => {
    pointer("pointerdown", 300, mid(0));
    pointer("pointermove", 302, mid(0)); // within the 3 px threshold
    pointer("pointerup", 302, mid(0));
    nextFrame();
    await Promise.resolve();
    expect(selectionStore.getState().clips).toEqual(["m2"]);
    expect(log).toEqual([]);

    pointer("pointerdown", 100, mid(0), { ctrlKey: true });
    pointer("pointerup", 100, mid(0), { ctrlKey: true });
    expect(selectionStore.getState().clips).toEqual(["m1", "m2"]);
    pointer("pointerdown", 100, mid(0), { ctrlKey: true });
    pointer("pointerup", 100, mid(0), { ctrlKey: true });
    expect(selectionStore.getState().clips).toEqual(["m2"]);
  });

  it("selects the gap under a click between clips, except on a locked track", () => {
    useProjectStore.setState({
      state: {
        ...project,
        project: {
          ...project.project,
          tracks: [
            {
              id: "main",
              kind: "video",
              locked: false,
              clips: [
                { id: "m1", start: 0, duration: 2 * S, link: null },
                { id: "m2", start: 3 * S, duration: S, link: null },
              ],
            },
            {
              id: "locked",
              kind: "audio",
              locked: true,
              clips: [{ id: "a1", start: S, duration: S, link: null }],
            },
          ],
        },
      } as unknown as ProjectState,
    });
    selectionStore.setState({ clips: ["m1"] });
    pointer("pointerdown", 250, mid(0));
    pointer("pointerup", 250, mid(0));
    expect(selectionStore.getState()).toEqual({ clips: [], gap: { track: "main", at: 2.5 * S }, cut: null });

    pointer("pointerdown", 50, mid(1));
    pointer("pointerup", 50, mid(1));
    expect(selectionStore.getState()).toEqual({ clips: [], gap: null, cut: null });
    expect(log).toEqual([]);
  });

  it("clears the selection on a click on empty space", () => {
    selectionStore.setState({ clips: ["m1"] });
    pointer("pointerdown", 900, mid(0));
    pointer("pointerup", 900, mid(0));
    expect(selectionStore.getState().clips).toEqual([]);
  });

  it("moves a clip as one gesture: updates per frame, one commit", async () => {
    pointer("pointerdown", 300, mid(0));
    pointer("pointermove", 340, mid(0));
    pointer("pointermove", 350, mid(0));
    nextFrame();
    await vi.waitFor(() => expect(log).toHaveLength(1));
    pointer("pointerup", 360, mid(0));
    const track = JSON.stringify({ kind: "existing", track: "main" });
    await vi.waitFor(() =>
      expect(log).toEqual([`update move m2 m2 2.5 ${track}`, `commit move m2 m2 2.6 ${track}`]),
    );
  });

  it("selects the cut on a click at a clip edge next to it; a drag still trims", () => {
    pointer("pointerdown", 198, mid(0));
    pointer("pointerup", 198, mid(0));
    expect(selectionStore.getState()).toMatchObject({ clips: [], cut: { clip: "m1" } });
    pointer("pointerdown", 201, mid(0));
    pointer("pointerup", 201, mid(0));
    expect(selectionStore.getState().cut).toEqual({ clip: "m1" });
    // The start of the first clip is no cut: the click selects the clip.
    pointer("pointerdown", 1, mid(0));
    pointer("pointerup", 1, mid(0));
    expect(selectionStore.getState()).toMatchObject({ clips: ["m1"], cut: null });
    expect(log).toEqual([]);
  });

  describe("with a transition on the cut", () => {
    // Window of 0.5 s around the cut at 200 px: 175..225 px, drawn in the lower half of the lane.
    const low = trackTop(0) + TRACK_HEIGHT - 10;
    beforeEach(() => {
      const [main, ...rest] = project.project.tracks;
      useProjectStore.setState({
        state: {
          ...project,
          project: {
            ...project.project,
            tracks: [
              {
                ...main,
                clips: main?.clips.map((clip) =>
                  clip.id === "m1"
                    ? {
                        ...clip,
                        transition: {
                          effect: { id: "cross-dissolve", version: 1 },
                          duration: S / 2,
                          params: {},
                          missing: false,
                        },
                      }
                    : clip,
                ),
              },
              ...rest,
            ],
          },
        } as unknown as ProjectState,
      });
    });

    it("selects the transition on a click without a gesture", () => {
      pointer("pointerdown", 205, low);
      pointer("pointerup", 205, low);
      expect(selectionStore.getState()).toMatchObject({ clips: [], cut: { clip: "m1" } });
      expect(log).toEqual([]);
    });

    it("drags an edge as absolute durations, symmetric around the cut", async () => {
      pointer("pointerdown", 224, low);
      pointer("pointermove", 234, low);
      nextFrame();
      await vi.waitFor(() => expect(log).toEqual(["update transition m1 0.7"]));
      pointer("pointerup", 234, low);
      await vi.waitFor(() => expect(log).toEqual(["update transition m1 0.7", "commit transition m1 0.7"]));
    });

    it("shortens from the left edge and keeps at least two frames", async () => {
      pointer("pointerdown", 176, low);
      pointer("pointermove", 300, low);
      pointer("pointerup", 300, low);
      await vi.waitFor(() => expect(log).toEqual(["commit transition m1 0.02"]));
    });

    it("leaves the upper half of the clips to clip edits", () => {
      pointer("pointerdown", 215, mid(0) - 10);
      pointer("pointerup", 215, mid(0) - 10);
      expect(selectionStore.getState()).toMatchObject({ clips: ["m2"], cut: null });
    });
  });

  it("trims from an edge and snaps to the playhead unless Alt is held", async () => {
    playheadStore.setState({ time: 4 * S });
    pointer("pointerdown", 499, mid(0));
    pointer("pointermove", 405, mid(0));
    nextFrame();
    await vi.waitFor(() => expect(log).toEqual(["update trim m2 end 4"]));
    expect(overlay.snapLine).toBe(4 * S);
    pointer("pointerup", 405, mid(0), { altKey: true });
    await vi.waitFor(() => expect(log).toEqual(["update trim m2 end 4", "commit trim m2 end 4.06"]));
    expect(overlay.snapLine).toBeNull();
  });

  it("cancels the gesture on Escape and ignores the rest of the drag", async () => {
    pointer("pointerdown", 300, mid(0));
    pointer("pointermove", 340, mid(0));
    nextFrame();
    await vi.waitFor(() => expect(log).toHaveLength(1));
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", cancelable: true }));
    pointer("pointermove", 360, mid(0));
    pointer("pointerup", 360, mid(0));
    nextFrame();
    await vi.waitFor(() => expect(log.at(-1)).toBe("cancel"));
    expect(log).toHaveLength(2);
  });

  it("cancels on lost pointer capture", async () => {
    pointer("pointerdown", 300, mid(0));
    pointer("pointermove", 340, mid(0));
    pointer("lostpointercapture", 340, mid(0));
    await vi.waitFor(() => expect(log).toEqual(["cancel"]));
  });

  it("commits the last accepted value when the final one is rejected", async () => {
    let reject = false;
    mockCommands({
      moveClips: ({ start, phase }) => {
        log.push(`${phase} ${start / S}`);
        // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- Tauri rejects with the IpcError itself
        return reject ? Promise.reject(overlap) : null;
      },
    });
    pointer("pointerdown", 300, mid(0));
    pointer("pointermove", 340, mid(0));
    nextFrame();
    await vi.waitFor(() => expect(log).toEqual(["update 2.4"]));
    reject = true;
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    pointer("pointermove", 380, mid(0));
    nextFrame();
    await vi.waitFor(() => expect(log).toEqual(["update 2.4", "update 2.8"]));
    await vi.waitFor(() => expect(canvas.style.cursor).toBe("not-allowed"));
    reject = false;
    pointer("pointerup", 390, mid(0));
    await vi.waitFor(() => expect(log).toEqual(["update 2.4", "update 2.8", "commit 2.4"]));
  });

  it("does not drag clips on a locked track", async () => {
    pointer("pointerdown", 50, mid(1));
    pointer("pointermove", 90, mid(1));
    pointer("pointerup", 90, mid(1));
    nextFrame();
    await Promise.resolve();
    expect(log).toEqual([]);
    expect(selectionStore.getState().clips).toEqual(["a1"]);
  });

  it("selects with a marquee, linked groups included", () => {
    pointer("pointerdown", 900, trackTop(0) + 10);
    pointer("pointermove", 150, mid(0));
    expect(overlay.marquee).not.toBeNull();
    expect(selectionStore.getState().clips).toEqual(["m1", "m2"]);
    pointer("pointerup", 150, mid(0));
    expect(overlay.marquee).toBeNull();
    expect(selectionStore.getState().clips).toEqual(["m1", "m2"]);
  });

  it("seeks on the ruler: exact on press, scrub while dragging, exact on release", async () => {
    const seeks = () => log.filter((entry) => entry.startsWith("seek"));
    pointer("pointerdown", 250, 5);
    expect(playheadStore.getState().time).toBe(2.5 * S);
    await vi.waitFor(() => expect(seeks()).toEqual(["seek exact 2.5"]));
    pointer("pointermove", 260, 5);
    nextFrame();
    await vi.waitFor(() => expect(seeks()).toEqual(["seek exact 2.5", "seek scrub 2.6"]));
    pointer("pointerup", 260, 5);
    expect(playheadStore.getState().time).toBe(2.6 * S);
    await vi.waitFor(() => expect(seeks()).toEqual(["seek exact 2.5", "seek scrub 2.6", "seek exact 2.6"]));
  });

  it("ruler seeks land on the project frame grid", async () => {
    pointer("pointerdown", 250.4, 5);
    expect(playheadStore.getState().time).toBe(2.5 * S);
    pointer("pointermove", 259.7, 5);
    nextFrame();
    pointer("pointerup", 259.7, 5);
    expect(playheadStore.getState().time).toBe(2.6 * S);
    await vi.waitFor(() =>
      expect(log.filter((entry) => entry.startsWith("seek exact"))).toEqual([
        "seek exact 2.5",
        "seek exact 2.6",
      ]),
    );
  });

  it("a click on the ruler is a single exact seek", async () => {
    pointer("pointerdown", 100, 5);
    pointer("pointerup", 100, 5);
    await vi.waitFor(() => expect(log).toEqual(["seek exact 1"]));
  });

  describe("volume line", () => {
    // An unlocked audio track with music at 100 %; its span is 46 px, so 11.5 px is 100 %.
    const span = volumeSpan(trackTop(1), TRACK_HEIGHT);
    const line = volumeY(1, span);
    const withMusic = (locked: boolean, keyframes: unknown[] = []) =>
      useProjectStore.setState({
        state: {
          ...project,
          project: {
            ...project.project,
            tracks: [
              project.project.tracks[0],
              {
                id: "music",
                kind: "audio",
                locked,
                clips: [
                  {
                    id: "song",
                    start: 0,
                    duration: 3 * S,
                    link: null,
                    audio: { volume: { value: 1, keyframes }, fadeIn: 0, fadeOut: 0 },
                  },
                ],
              },
            ],
          },
        } as unknown as ProjectState,
      });

    beforeEach(() => withMusic(false));

    it("shows a vertical resize cursor over the line", () => {
      pointer("pointermove", 100, line);
      expect(canvas.style.cursor).toBe("ns-resize");
      pointer("pointermove", 100, line - 10);
      expect(canvas.style.cursor).toBe("");
    });

    it("drags the volume as one gesture with a readout, and never moves the clip", async () => {
      pointer("pointerdown", 100, line + 2);
      pointer("pointermove", 150, line + 2 - 11.5);
      expect(overlay.readout).toMatchObject({ x: 150, text: "200 % · +6.0 dB" });
      nextFrame();
      await vi.waitFor(() => expect(log).toHaveLength(1));
      expect(log[0]).toMatch(/^update volume song 2(\.0+\d*)? null$/);
      pointer("pointerup", 150, line + 2 + 5.75);
      await vi.waitFor(() => expect(log).toHaveLength(2));
      expect(log[1]).toBe("commit volume song 0.5 null");
      expect(overlay.readout).toBeNull();
    });

    it("changes nothing on a plain click on the line", async () => {
      pointer("pointerdown", 100, line);
      pointer("pointerup", 100, line);
      nextFrame();
      await Promise.resolve();
      expect(log).toEqual([]);
      expect(selectionStore.getState().clips).toEqual(["song"]);
    });

    it("cancels on Escape", async () => {
      pointer("pointerdown", 100, line);
      pointer("pointermove", 100, line - 10);
      nextFrame();
      await vi.waitFor(() => expect(log).toHaveLength(1));
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", cancelable: true }));
      pointer("pointermove", 100, line - 20);
      pointer("pointerup", 100, line - 20);
      await vi.waitFor(() => expect(log.at(-1)).toBe("cancel"));
      expect(log).toHaveLength(2);
      expect(overlay.readout).toBeNull();
    });

    it("does not drag the line on a locked track", async () => {
      withMusic(true);
      pointer("pointermove", 100, line);
      expect(canvas.style.cursor).toBe("");
      pointer("pointerdown", 100, line);
      pointer("pointermove", 100, line - 20);
      pointer("pointerup", 100, line - 20);
      nextFrame();
      await Promise.resolve();
      expect(log.filter((entry) => entry.includes("volume"))).toEqual([]);
    });

    describe("keyframed", () => {
      // Points at 0.5 s (100 %) and 2 s (200 %), linear between them.
      const keys = [
        { time: S / 2, value: 1, easing: "linear" },
        { time: 2 * S, value: 2, easing: "linear" },
      ];
      beforeEach(() => withMusic(false, keys));

      it("does nothing when a segment is dragged, and hints Ctrl+click", async () => {
        const y = volumeY(1.5, span); // halfway along the linear segment, at 1.25 s
        pointer("pointermove", 125, y);
        expect(canvas.style.cursor).toBe("copy");
        pointer("pointerdown", 125, y);
        pointer("pointermove", 125, y - 20);
        pointer("pointerup", 125, y - 20);
        nextFrame();
        await Promise.resolve();
        expect(log).toEqual([]);
        expect(selectionStore.getState().clips).toEqual(["song"]);
      });

      it("drags a point in time and value as one setVolumeKeyframe gesture", async () => {
        const y = volumeY(1, span);
        pointer("pointermove", 50, y);
        expect(canvas.style.cursor).toBe("move");
        pointer("pointerdown", 50, y);
        // 30 px right (0.3 s) and 11.5 px up (+100 %).
        pointer("pointermove", 80, y - 11.5);
        expect(overlay.readout).toMatchObject({ text: "200 % · +6.0 dB" });
        nextFrame();
        await vi.waitFor(() => expect(log).toHaveLength(1));
        expect(log[0]).toMatch(/^update point song 0.5 0.8 2(\.0+\d*)?$/);
        pointer("pointerup", 80, y - 11.5);
        await vi.waitFor(() => expect(log).toHaveLength(2));
        expect(log[1]).toMatch(/^commit point song 0.5 0.8 2(\.0+\d*)?$/);
        expect(overlay.readout).toBeNull();
      });

      it("snaps a dragged point's time to the playhead unless Alt is held", async () => {
        playheadStore.setState({ time: S });
        const y = volumeY(1, span);
        pointer("pointerdown", 50, y);
        pointer("pointermove", 96, y);
        nextFrame();
        await vi.waitFor(() => expect(log).toHaveLength(1));
        expect(log[0]).toBe("update point song 0.5 1 1");
        expect(overlay.snapLine).toBe(S);
        pointer("pointermove", 96, y, { altKey: true });
        nextFrame();
        await vi.waitFor(() => expect(log).toHaveLength(2));
        expect(log[1]).toBe("update point song 0.5 0.96 1");
        pointer("pointerup", 96, y, { altKey: true });
      });

      it("Ctrl+click toggles a point: adds one on the line, removes the one clicked", async () => {
        pointer("pointerdown", 125, volumeY(1.5, span), { ctrlKey: true });
        pointer("pointerup", 125, volumeY(1.5, span), { ctrlKey: true });
        await vi.waitFor(() => expect(log).toEqual(["toggle song 1.25"]));
        pointer("pointerdown", 201, volumeY(2, span), { ctrlKey: true });
        pointer("pointerup", 201, volumeY(2, span), { ctrlKey: true });
        await vi.waitFor(() => expect(log).toEqual(["toggle song 1.25", "toggle song 2"]));
        // The selection is left alone.
        expect(selectionStore.getState().clips).toEqual([]);
      });
    });

    it("Ctrl+click on a static line adds the first point", async () => {
      pointer("pointerdown", 100, line, { ctrlKey: true });
      pointer("pointerup", 100, line, { ctrlKey: true });
      await vi.waitFor(() => expect(log).toEqual(["toggle song 1"]));
    });

    describe("fade handles", () => {
      const band = trackTop(1) + 5;

      it("drags the fade-in handle inward on whole frames with a readout", async () => {
        pointer("pointermove", 3, band);
        expect(canvas.style.cursor).toBe("ew-resize");
        pointer("pointerdown", 3, band);
        pointer("pointermove", 123.4, band);
        expect(overlay.readout).toMatchObject({ text: "Fade in 1.2 s" });
        nextFrame();
        await vi.waitFor(() => expect(log).toHaveLength(1));
        expect(log[0]).toBe(`update fadeIn song ${1.2 * S} null`);
        pointer("pointerup", 123.4, band);
        await vi.waitFor(() => expect(log).toHaveLength(2));
        expect(log[1]).toBe(`commit fadeIn song ${1.2 * S} null`);
      });

      it("drags the fade-out handle leftward and clamps it to the clip", async () => {
        pointer("pointerdown", 297, band);
        pointer("pointermove", -500, band);
        nextFrame();
        await vi.waitFor(() => expect(log).toHaveLength(1));
        expect(log[0]).toBe(`update fadeOut song ${3 * S} null`);
        pointer("pointerup", -500, band);
      });

      it("has no handles on a locked track", async () => {
        withMusic(true);
        pointer("pointermove", 3, band);
        expect(canvas.style.cursor).not.toBe("ew-resize");
        pointer("pointerdown", 150, band);
        pointer("pointermove", 200, band);
        pointer("pointerup", 200, band);
        nextFrame();
        await Promise.resolve();
        expect(log.filter((entry) => entry.includes("fade"))).toEqual([]);
      });
    });
  });
});
