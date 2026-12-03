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
    clip("mirrored", {
      start: 2 * S,
      audio: null,
      visual: visual({
        scale: { value: { x: -1, y: 1 } },
        rotation: { value: 300 },
        crop: { value: { left: 0.2, top: 0.1, right: 0, bottom: 0.3 } },
        flip: { horizontal: false, vertical: true },
      }),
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

const property = (clips: string[], value: unknown) => [
  "setClipProperty",
  { clips, value, at: null, phase: "commit" },
];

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

  it("sends a typed position in canvas pixels as fractions, one axis at a time", async () => {
    show(["moved"]);
    type(field(tr.positionX), "-960 px");
    type(field(tr.positionY), "540");
    await settle();
    expect(calls).toEqual([
      property(["moved"], { property: "positionX", value: -0.5 }),
      property(["moved"], { property: "positionY", value: 0.5 }),
    ]);
  });

  it("locks the aspect of a uniform clip: one value drives both axes", async () => {
    show(["video"]);
    expect(button(tr.lockAspect).getAttribute("aria-pressed")).toBe("true");
    expect(transform().queryByLabelText(tr.scaleHeight, { selector: "input" })).toBeNull();
    type(field(tr.scale), "150");
    await settle();
    expect(calls).toEqual([property(["video"], { property: "scaleXKeepRatio", value: 1.5 })]);
  });

  it("unlocks to scale the axes apart, and clamps the typed percent", async () => {
    show(["video"]);
    fireEvent.click(button(tr.lockAspect));
    type(field(tr.scaleWidth), "50");
    type(field(tr.scaleHeight), "0");
    await settle();
    expect(calls).toEqual([
      property(["video"], { property: "scaleX", value: 0.5 }),
      property(["video"], { property: "scaleY", value: 0.01 }),
    ]);
  });

  it("starts unlocked for a non-uniform clip and keeps the ratio once locked", async () => {
    show(["moved"]);
    expect(button(tr.lockAspect).getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(button(tr.lockAspect));
    type(field(tr.scale), "400");
    await settle();
    // Rust keeps the clip's 2:1 ratio (y becomes 2).
    expect(calls).toEqual([property(["moved"], { property: "scaleXKeepRatio", value: 4 })]);
  });

  it("rotates by 90° as one commit", async () => {
    show(["moved"]);
    fireEvent.click(button(tr.rotate90));
    await settle();
    expect(calls).toEqual([property(["moved"], { property: "rotateBy", value: 90 })]);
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
    expect(calls).toEqual([property(["moved"], { property: "flipVertical", value: true })]);
  });

  it("sends crop and fit only to the clips with a picture", async () => {
    show(["video", "color"]);
    fireEvent.click(button(tr.fitModes.fill));
    type(field(tr.cropFields.left), "10");
    await settle();
    expect(calls).toEqual([
      property(["video"], { property: "fit", value: "fill" }),
      property(["video"], { property: "cropLeft", value: 0.1 }),
    ]);
  });

  it("hides crop and fit for a colour clip", () => {
    show(["color"]);
    expect(transform().queryByRole("group", { name: tr.crop })).toBeNull();
    expect(transform().queryByRole("group", { name: tr.fit })).toBeNull();
  });

  it("clamps a typed crop inset to leave the minimum visible", async () => {
    show(["video"]);
    type(field(tr.cropFields.right), "120");
    await settle();
    expect(calls).toEqual([property(["video"], { property: "cropRight", value: 0.99 })]);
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
    expect(calls).toEqual([property(["video", "moved"], { property: "flipHorizontal", value: true })]);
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

describe("Transform fields on clips that differ", () => {
  const both = ["moved", "mirrored"];

  it("sends only the edited position axis", async () => {
    show(both);
    type(field(tr.positionX), "960");
    type(field(tr.positionY), "-270");
    await settle();
    expect(calls).toEqual([
      property(both, { property: "positionX", value: 0.5 }),
      property(both, { property: "positionY", value: -0.25 }),
    ]);
  });

  it("sends only the edited scale axis when unlocked", async () => {
    show(both);
    expect(button(tr.lockAspect).getAttribute("aria-pressed")).toBe("false");
    type(field(tr.scaleWidth), "300");
    type(field(tr.scaleHeight), "-50");
    await settle();
    expect(calls).toEqual([
      property(both, { property: "scaleX", value: 3 }),
      property(both, { property: "scaleY", value: -0.5 }),
    ]);
  });

  it("keeps each clip's own ratio with the aspect lock", async () => {
    show(both);
    fireEvent.click(button(tr.lockAspect));
    type(field(tr.scale), "250");
    await settle();
    expect(calls).toEqual([property(both, { property: "scaleXKeepRatio", value: 2.5 })]);
  });

  it("gives a stepped scale the first clip's sign on the edited axis only", async () => {
    // "moved" (x 2) comes first in timeline order, "mirrored" (x -1) second.
    show(both);
    fireEvent.keyDown(transform().getByRole("slider", { name: tr.scaleWidth }), { key: "End" });
    await settle();
    expect(calls).toEqual([property(both, { property: "scaleX", value: 100 })]);
  });

  it("turns each clip by 90° from its own angle", async () => {
    show(both);
    fireEvent.click(button(tr.rotate90));
    await settle();
    expect(calls).toEqual([property(both, { property: "rotateBy", value: 90 })]);
  });

  it("sets a typed absolute rotation on every clip", async () => {
    show(both);
    type(field(tr.rotation), "30");
    await settle();
    expect(calls).toEqual([property(both, { property: "rotation", value: 30 })]);
  });

  it("sends each crop edge on its own", async () => {
    show(both);
    type(field(tr.cropFields.left), "5");
    type(field(tr.cropFields.top), "15");
    type(field(tr.cropFields.right), "25");
    type(field(tr.cropFields.bottom), "35");
    await settle();
    expect(calls).toEqual([
      property(both, { property: "cropLeft", value: 0.05 }),
      property(both, { property: "cropTop", value: 0.15 }),
      property(both, { property: "cropRight", value: 0.25 }),
      property(both, { property: "cropBottom", value: 0.35 }),
    ]);
  });

  it("sends each flip flag on its own, turning a mixed one on", async () => {
    show(both);
    fireEvent.click(button(tr.flipHorizontal));
    fireEvent.click(button(tr.flipVertical));
    await settle();
    expect(calls).toEqual([
      property(both, { property: "flipHorizontal", value: true }),
      property(both, { property: "flipVertical", value: true }),
    ]);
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
