import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { mockCommands } from "@/bindings";
import { t } from "@/i18n";
import { useProjectStore } from "@/stores/projectStore";
import { clearSelection, setSelection } from "@/stores/selectionStore";

import { Inspector } from "./Inspector";
import { clip, projectState, S, track, visual } from "./testProject";
import { cropForRatio, VISUAL_KEYS } from "./transformValues";

/** Every command the inspector sent, as `[command, args]`. */
let calls: [string, unknown][];

const tr = t.inspector.transform;

const tracks = (locked = false) => [
  track(
    "main",
    "video",
    [
      clip("video", { visual: visual() }),
      clip("moved", {
        start: 2 * S,
        visual: visual({
          position: { value: { x: 0.25, y: -0.1 } },
          scale: { value: { x: 2, y: 1 } },
          rotation: { value: 45 },
          opacity: { value: 0.5 },
          flip: { horizontal: true, vertical: false },
        }),
      }),
      clip("color", {
        start: 4 * S,
        audio: null,
        visual: visual(),
        source: { kind: "color", color: "#ff0000ff" },
      }),
    ],
    locked,
  ),
  track("overlay", "video", [
    clip("tall", {
      audio: null,
      visual: visual(),
      source: { kind: "media", media: "tall", sourceIn: 0, speed: 100, reverse: false },
    }),
  ]),
];

function show(selected: string[], locked = false) {
  useProjectStore.setState({ state: projectState(tracks(locked)) });
  act(() => setSelection(selected));
  render(<Inspector />);
}

const transform = () => within(screen.getByRole("region", { name: tr.title }));
const field = (name: string) => transform().getByLabelText<HTMLInputElement>(name, { selector: "input" });
const button = (name: string) => transform().getByRole<HTMLButtonElement>("button", { name });

/** Types into a field and presses Enter. */
function type(input: HTMLElement, text: string) {
  fireEvent.change(input, { target: { value: text } });
  fireEvent.keyDown(input, { key: "Enter" });
  fireEvent.blur(input);
}

/** Lets the gesture queue send its calls. */
const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));

const property = (clips: string[], value: unknown) => ["setClipProperty", { clips, value, phase: "commit" }];

beforeEach(() => {
  calls = [];
  // Radix measures the slider thumb; jsdom has no ResizeObserver.
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  mockCommands({
    setClipProperty: (args) => (calls.push(["setClipProperty", args]), null),
    resetClipProperties: (args) => (calls.push(["resetClipProperties", args]), null),
    cancelGesture: () => null,
  });
});

afterEach(() => {
  act(() => clearSelection());
  useProjectStore.setState({ state: null });
  vi.unstubAllGlobals();
});

describe("Transform section (F1.70–F1.75)", () => {
  it("is listed first for a clip that draws and shows the values in display units", () => {
    show(["moved"]);
    const headings = screen.getAllByRole("heading", { level: 3 }).map((h) => h.textContent);
    expect(headings[0]).toBe(tr.title);
    expect(field(tr.positionX).value).toBe("480");
    expect(field(tr.positionY).value).toBe("-108");
    expect(field(tr.scaleWidth).value).toBe("200");
    expect(field(tr.scaleHeight).value).toBe("100");
    expect(field(tr.rotation).value).toBe("45");
    expect(field(tr.opacity).value).toBe("50");
    expect(button(tr.flipHorizontal).getAttribute("aria-pressed")).toBe("true");
    expect(button(tr.fitModes.fit).getAttribute("aria-pressed")).toBe("true");
  });

  it("sends a typed position in canvas pixels as fractions, keeping the other axis", async () => {
    show(["moved"]);
    type(field(tr.positionX), "-960 px");
    type(field(tr.positionY), "540");
    await settle();
    expect(calls).toEqual([
      property(["moved"], { property: "position", value: { x: -0.5, y: -0.1 } }),
      property(["moved"], { property: "position", value: { x: 0.25, y: 0.5 } }),
    ]);
  });

  it("locks the aspect of a uniform clip: one value drives both axes", async () => {
    show(["video"]);
    expect(button(tr.lockAspect).getAttribute("aria-pressed")).toBe("true");
    expect(transform().queryByLabelText(tr.scaleHeight, { selector: "input" })).toBeNull();
    type(field(tr.scale), "150");
    await settle();
    expect(calls).toEqual([property(["video"], { property: "scale", value: { x: 1.5, y: 1.5 } })]);
  });

  it("unlocks to scale the axes apart, and clamps the typed percent", async () => {
    show(["video"]);
    fireEvent.click(button(tr.lockAspect));
    type(field(tr.scaleWidth), "50");
    type(field(tr.scaleHeight), "0");
    await settle();
    expect(calls).toEqual([
      property(["video"], { property: "scale", value: { x: 0.5, y: 1 } }),
      property(["video"], { property: "scale", value: { x: 1, y: 0.01 } }),
    ]);
  });

  it("starts unlocked for a non-uniform clip and keeps the ratio once locked", async () => {
    show(["moved"]);
    expect(button(tr.lockAspect).getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(button(tr.lockAspect));
    type(field(tr.scale), "400");
    await settle();
    expect(calls).toEqual([property(["moved"], { property: "scale", value: { x: 4, y: 2 } })]);
  });

  it("rotates by 90° as one commit", async () => {
    show(["moved"]);
    fireEvent.click(button(tr.rotate90));
    await settle();
    expect(calls).toEqual([property(["moved"], { property: "rotation", value: 135 })]);
  });

  it("steps the opacity with the keyboard as one commit", async () => {
    show(["video"]);
    fireEvent.keyDown(transform().getByRole("slider", { name: tr.opacity }), { key: "ArrowLeft" });
    await settle();
    expect(calls).toEqual([property(["video"], { property: "opacity", value: 0.99 })]);
  });

  it("toggles a flip axis, keeping the other", async () => {
    show(["moved"]);
    fireEvent.click(button(tr.flipVertical));
    await settle();
    expect(calls).toEqual([
      property(["moved"], { property: "flip", value: { horizontal: true, vertical: true } }),
    ]);
  });

  it("sends crop and fit only to the clips with a picture", async () => {
    show(["video", "color"]);
    fireEvent.click(button(tr.fitModes.fill));
    type(field(tr.cropFields.left), "10");
    await settle();
    expect(calls).toEqual([
      property(["video"], { property: "fit", value: "fill" }),
      property(["video"], { property: "crop", value: { left: 0.1, top: 0, right: 0, bottom: 0 } }),
    ]);
  });

  it("hides crop and fit for a colour clip", () => {
    show(["color"]);
    expect(transform().queryByRole("group", { name: tr.crop })).toBeNull();
    expect(transform().queryByRole("group", { name: tr.fit })).toBeNull();
  });

  it("clamps a typed crop inset against the opposite one", async () => {
    show(["video"]);
    type(field(tr.cropFields.right), "120");
    await settle();
    expect(calls).toEqual([
      property(["video"], { property: "crop", value: { left: 0, top: 0, right: 0.99, bottom: 0 } }),
    ]);
  });

  it("crops a landscape source left and right for a ratio preset", async () => {
    show(["video"]);
    fireEvent.click(button(tr.cropPresetLabels["1:1"]));
    await settle();
    expect(calls).toEqual([property(["video"], { property: "crop", value: cropForRatio(1, 1920, 1080) })]);
  });

  it("crops a portrait source top and bottom for 16:9", async () => {
    show(["tall"]);
    fireEvent.click(button(tr.cropPresetLabels["16:9"]));
    await settle();
    const crop = cropForRatio(16 / 9, 1080, 1920);
    expect(crop.left).toBe(0);
    expect(calls).toEqual([property(["tall"], { property: "crop", value: crop })]);
  });

  it("turns the ratio presets off for pictures of different shapes, but keeps Free", () => {
    show(["video", "tall"]);
    expect(button(tr.cropPresetLabels["16:9"]).disabled).toBe(true);
    expect(button(tr.cropPresetLabels.free).disabled).toBe(false);
    expect(transform().getByText(tr.cropRatioUnavailable)).toBeTruthy();
  });

  it("shows mixed values as mixed", () => {
    show(["video", "moved"]);
    expect(field(tr.positionX).value).toBe("");
    expect(field(tr.positionX).getAttribute("placeholder")).toBe(t.inspector.mixed);
    expect(field(tr.opacity).getAttribute("placeholder")).toBe(t.inspector.mixed);
    expect(field(tr.rotation).getAttribute("placeholder")).toBe(t.inspector.mixed);
    expect(button(tr.flipHorizontal).getAttribute("aria-pressed")).toBe("mixed");
    expect(button(tr.flipVertical).getAttribute("aria-pressed")).toBe("false");
  });

  it("turns a mixed flip on for every clip", async () => {
    show(["video", "moved"]);
    fireEvent.click(button(tr.flipHorizontal));
    await settle();
    expect(calls).toEqual([
      property(["video", "moved"], { property: "flip", value: { horizontal: true, vertical: false } }),
    ]);
  });

  it("disables every control of a clip on a locked track", () => {
    show(["moved"], true);
    expect(field(tr.positionX).disabled).toBe(true);
    expect(field(tr.scaleWidth).disabled).toBe(true);
    expect(button(tr.rotate90).disabled).toBe(true);
    expect(button(tr.flipVertical).disabled).toBe(true);
    expect(button(tr.resets.position).disabled).toBe(true);
    expect(button(tr.resetAllLabel).disabled).toBe(true);
    expect(button(tr.cropPresetLabels["1:1"]).disabled).toBe(true);
  });
});

describe("Transform reset (F1.84)", () => {
  it("enables a property's reset only when it is off its default", () => {
    show(["moved"]);
    expect(button(tr.resets.position).disabled).toBe(false);
    expect(button(tr.resets.scale).disabled).toBe(false);
    expect(button(tr.resets.crop).disabled).toBe(true);
    expect(button(tr.resets.fit).disabled).toBe(true);
  });

  it("resets one property by its key", async () => {
    show(["moved"]);
    fireEvent.click(button(tr.resets.rotation));
    fireEvent.click(button(tr.resets.flip));
    await settle();
    expect(calls).toEqual([
      ["resetClipProperties", { clips: ["moved"], properties: ["rotation"] }],
      ["resetClipProperties", { clips: ["moved"], properties: ["flip"] }],
    ]);
  });

  it("resets all the visual keys of every selected clip, not the audio ones", async () => {
    show(["video", "moved"]);
    fireEvent.click(button(tr.resetAllLabel));
    await settle();
    expect(calls).toEqual([
      ["resetClipProperties", { clips: ["video", "moved"], properties: [...VISUAL_KEYS] }],
    ]);
    expect(VISUAL_KEYS).not.toContain("volume");
  });

  it("has nothing to reset for a clip at the defaults", () => {
    show(["video"]);
    expect(button(tr.resetAllLabel).disabled).toBe(true);
    expect(button(tr.resets.opacity).disabled).toBe(true);
  });
});
