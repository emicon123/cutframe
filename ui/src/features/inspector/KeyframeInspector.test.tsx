import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type ClipValues_Serialize, type Easing, mockCommands } from "@/bindings";
import { t } from "@/i18n";
import { clearKeyframeSelection, setKeyframeSelection } from "@/stores/keyframeSelectionStore";
import { setPlayhead } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { clearSelection, setSelection } from "@/stores/selectionStore";

import { Inspector } from "./Inspector";
import { audio, clip, projectState, S, track, visual } from "./testProject";

let calls: [string, unknown][];
let evaluated: ClipValues_Serialize;

const tr = t.inspector.transform;
const tk = t.keyframes;
const key = <T,>(time: number, value: T, easing: Easing = "linear") => ({ time, value, easing });

/** "still" at 0-2 s, "moving" at 2-4 s with position keyframes at 0 and 1 s (clip-local). */
const tracks = () => [
  track("main", "video", [
    clip("still", { visual: visual(), audio: audio() }),
    clip("moving", {
      start: 2 * S,
      audio: audio({ volume: { value: 1, keyframes: [key(0, 1, "easeIn"), key(S, 0.5)] } }),
      visual: visual({
        position: {
          value: { x: 0, y: 0 },
          keyframes: [key(0, { x: 0, y: 0 }, "easeIn"), key(S, { x: 0.5, y: 0 })],
        },
      }),
    }),
  ]),
];

function show(selected: string[], playhead: number) {
  useProjectStore.setState({ state: projectState(tracks()) });
  act(() => {
    setPlayhead(playhead);
    setSelection(selected);
  });
  render(<Inspector />);
}

const region = (name: string) => within(screen.getByRole("region", { name }));
const diamond = (property: string) =>
  screen.getByRole<HTMLButtonElement>("button", {
    name: new RegExp(`^${property}: (add|remove) keyframe$`),
  });
/** Lets rAF throttles, the evaluate queue and the gesture queue run. */
const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 30)));

beforeEach(() => {
  calls = [];
  evaluated = {
    visual: {
      position: { x: 0.25, y: 0 },
      scale: { x: 1, y: 1 },
      rotation: 0,
      opacity: 1,
      crop: {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
      },
    },
    volume: 0.75,
    effects: [],
  };
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  const record = (name: string) => (args: unknown) => (calls.push([name, args]), null);
  mockCommands({
    setClipProperty: record("setClipProperty"),
    toggleKeyframe: record("toggleKeyframe"),
    removeKeyframes: record("removeKeyframes"),
    setKeyframeEasing: record("setKeyframeEasing"),
    clearAnimation: record("clearAnimation"),
    evaluateClip: (args) => (calls.push(["evaluateClip", args]), evaluated),
    cancelGesture: () => null,
  });
});

afterEach(() => {
  act(() => {
    clearSelection();
    clearKeyframeSelection();
    setPlayhead(0);
  });
  useProjectStore.setState({ state: null });
  vi.unstubAllGlobals();
});

describe("keyframe diamonds (F2.53, F2.54, F2.57)", () => {
  it("adds the first keyframe of a static property at the playhead", () => {
    show(["still"], S / 2);
    const button = diamond(tr.position);
    expect(button.dataset.state).toBe("static");
    fireEvent.click(button);
    expect(calls).toContainEqual([
      "toggleKeyframe",
      { targets: [{ clip: "still", target: { kind: "clip", property: "position" } }], at: S / 2 },
    ]);
  });

  it("is filled on a keyframe and removes it", async () => {
    show(["moving"], 3 * S);
    await settle();
    const button = diamond(tr.position);
    expect(button.dataset.state).toBe("on");
    expect(button.getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(button);
    expect(calls).toContainEqual([
      "removeKeyframes",
      { keys: [{ clip: "moving", target: { kind: "clip", property: "position" }, time: S }] },
    ]);
    // Opacity is not animated on this clip.
    expect(diamond(tr.opacity).dataset.state).toBe("static");
  });

  it("is hollow between keyframes and shows the values from evaluateClip", async () => {
    show(["moving"], 2 * S + S / 2);
    await settle();
    expect(diamond(tr.position).dataset.state).toBe("between");
    expect(calls).toContainEqual(["evaluateClip", { clip: "moving", at: 2 * S + S / 2 }]);
    const field = region(tr.title).getByLabelText<HTMLInputElement>(tr.positionX, { selector: "input" });
    // 0.25 of a 1920 px canvas.
    expect(field.value).toBe("480");
    const volume = region(t.inspector.audio.title).getByLabelText<HTMLInputElement>(
      t.inspector.audio.volume,
      {
        selector: "input",
      },
    );
    expect(volume.value).toBe("75");
    expect(diamond(t.inspector.audio.volume).dataset.state).toBe("between");
  });

  it("writes an edit of an animated property as the keyframe at the playhead", async () => {
    show(["moving"], 2 * S + S / 2);
    await settle();
    const field = region(tr.title).getByLabelText(tr.positionX, { selector: "input" });
    fireEvent.change(field, { target: { value: "960" } });
    fireEvent.keyDown(field, { key: "Enter" });
    fireEvent.blur(field);
    await settle();
    expect(calls).toContainEqual([
      "setClipProperty",
      { clips: ["moving"], value: { property: "positionX", value: 0.5 }, at: 2 * S + S / 2, phase: "commit" },
    ]);
  });

  it("keeps a static property's edits static", async () => {
    show(["moving"], 2 * S + S / 2);
    const field = region(tr.title).getByLabelText(tr.opacity, { selector: "input" });
    fireEvent.change(field, { target: { value: "50" } });
    fireEvent.keyDown(field, { key: "Enter" });
    fireEvent.blur(field);
    await settle();
    expect(calls).toContainEqual([
      "setClipProperty",
      { clips: ["moving"], value: { property: "opacity", value: 0.5 }, at: null, phase: "commit" },
    ]);
  });

  it("makes an animated property read-only while the playhead is outside the clip", async () => {
    show(["moving"], S);
    await settle();
    const field = region(tr.title).getByLabelText<HTMLInputElement>(tr.positionX, { selector: "input" });
    expect(field.disabled).toBe(true);
    expect(diamond(tr.position).disabled).toBe(true);
    expect(diamond(tr.position).title).toBe(tk.outside);
  });
});

describe("Keyframes section (F2.57, F2.59, F2.60)", () => {
  const section = () => region(tk.title);

  it("toggles keyframes of the whole clip at the playhead", () => {
    show(["still"], S / 2);
    fireEvent.click(section().getByRole("button", { name: tk.addHere }));
    expect(calls).toContainEqual([
      "toggleKeyframe",
      {
        targets: ["position", "scale", "rotation", "opacity"].map((property) => ({
          clip: "still",
          target: { kind: "clip", property },
        })),
        at: S / 2,
      },
    ]);
    expect(section().getByRole<HTMLButtonElement>("button", { name: tk.clear }).disabled).toBe(true);
    expect(section().getByRole<HTMLButtonElement>("button", { name: tk.next }).disabled).toBe(true);
  });

  it("sets an easing preset on the keyframes at the playhead and shows the current one", async () => {
    show(["moving"], 2 * S);
    await settle();
    const easeIn = section().getByRole("button", { name: tk.easing.names.easeIn });
    expect(easeIn.getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(section().getByRole("button", { name: tk.easing.names.hold }));
    expect(calls).toContainEqual([
      "setKeyframeEasing",
      {
        keys: [
          { clip: "moving", target: { kind: "clip", property: "position" }, time: 0 },
          { clip: "moving", target: { kind: "clip", property: "volume" }, time: 0 },
        ],
        easing: "hold",
      },
    ]);
  });

  it("prefers the diamonds selected on the timeline", async () => {
    show(["moving"], 2 * S);
    act(() => setKeyframeSelection([{ clip: "moving", time: S }]));
    await settle();
    fireEvent.click(section().getByRole("button", { name: tk.easing.names.easeOut }));
    expect(calls).toContainEqual([
      "setKeyframeEasing",
      {
        keys: [
          { clip: "moving", target: { kind: "clip", property: "position" }, time: S },
          { clip: "moving", target: { kind: "clip", property: "volume" }, time: S },
        ],
        easing: "easeOut",
      },
    ]);
  });

  it("sets a custom curve from the graph's control points", async () => {
    show(["moving"], 2 * S);
    await settle();
    const point = section().getByRole("button", { name: /^Curve point 2/ });
    fireEvent.keyDown(point, { key: "ArrowUp", shiftKey: true });
    expect(calls).toContainEqual([
      "setKeyframeEasing",
      expect.objectContaining({ easing: { bezier: { x1: 0.42, y1: 0, x2: 1, y2: 1.1 } } }),
    ]);
  });

  it("clears the animation, keeping the values at the playhead", async () => {
    show(["moving"], 2 * S + S / 2);
    await settle();
    fireEvent.click(section().getByRole("button", { name: tk.clear }));
    expect(calls).toContainEqual([
      "clearAnimation",
      {
        targets: [
          { clip: "moving", target: { kind: "clip", property: "position" } },
          { clip: "moving", target: { kind: "clip", property: "volume" } },
        ],
        at: 2 * S + S / 2,
      },
    ]);
  });
});
