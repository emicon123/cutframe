import { mockConvertFileSrc } from "@tauri-apps/api/mocks";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type CanvasBackground, mockCommands } from "@/bindings";
import { t } from "@/i18n";
import { useProjectStore } from "@/stores/projectStore";

import { Inspector } from "./Inspector";
import { MEDIA, projectState } from "./testProject";

/** Every background the inspector sent, as `phase background`. */
let calls: { background: CanvasBackground; phase: string }[];
let frames: FrameRequestCallback[];

const tc = t.inspector.canvas;

function show(background: CanvasBackground, media = MEDIA) {
  const state = projectState([]);
  useProjectStore.setState({ state: { ...state, project: { ...state.project, background, media } } });
  render(<Inspector />);
}

const canvas = () => within(screen.getByRole("region", { name: tc.title }));
const kind = (name: string) => canvas().getByRole<HTMLButtonElement>("button", { name });

function type(input: HTMLElement, text: string) {
  fireEvent.change(input, { target: { value: text } });
  fireEvent.keyDown(input, { key: "Enter" });
  fireEvent.blur(input);
}

function nextFrame() {
  const due = frames;
  frames = [];
  for (const callback of due) callback(0);
}

const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));

beforeEach(() => {
  calls = [];
  frames = [];
  mockConvertFileSrc("windows");
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => frames.push(callback));
  vi.stubGlobal("cancelAnimationFrame", () => undefined);
  mockCommands({
    setCanvasBackground: (args) => (calls.push(args), null),
    cancelGesture: () => null,
  });
});

afterEach(() => {
  useProjectStore.setState({ state: null });
  vi.unstubAllGlobals();
});

describe("Canvas section (F1.76)", () => {
  it("shows the background with the project when no clip is selected", () => {
    show({ kind: "color", color: "#102030ff" });
    expect(kind(tc.kinds.color).getAttribute("aria-pressed")).toBe("true");
    const hex = canvas().getByLabelText<HTMLInputElement>(tc.colorHex);
    expect(hex.value).toBe("#102030");
    const picker = canvas().getByLabelText<HTMLInputElement>(tc.color);
    expect(picker.value).toBe("#102030");
  });

  it("sends a typed hex colour as one commit", async () => {
    show({ kind: "color", color: "#000000ff" });
    type(canvas().getByLabelText(tc.colorHex), "#f80");
    await settle();
    expect(calls).toEqual([{ background: { kind: "color", color: "#ff8800ff" }, phase: "commit" }]);
  });

  it("sends the colour picker's drag as updates and its change as the commit", async () => {
    show({ kind: "color", color: "#000000ff" });
    const picker = canvas().getByLabelText(tc.color);
    fireEvent.input(picker, { target: { value: "#112233" } });
    nextFrame();
    await settle();
    fireEvent.change(picker, { target: { value: "#445566" } });
    await settle();
    expect(calls).toEqual([
      { background: { kind: "color", color: "#112233ff" }, phase: "update" },
      { background: { kind: "color", color: "#445566ff" }, phase: "commit" },
    ]);
  });

  it("switches the kind with one commit each", async () => {
    show({ kind: "color", color: "#000000ff" });
    fireEvent.click(kind(tc.kinds.color));
    fireEvent.click(kind(tc.kinds.blur));
    fireEvent.click(kind(tc.kinds.image));
    await settle();
    expect(calls).toEqual([
      { background: { kind: "blur", amount: 0.5 }, phase: "commit" },
      { background: { kind: "image", media: "img" }, phase: "commit" },
    ]);
  });

  it("drives the blur amount as a slider with a number field", async () => {
    show({ kind: "blur", amount: 0.25 });
    const field = canvas().getByLabelText<HTMLInputElement>(tc.blur, { selector: "input" });
    expect(field.value).toBe("25");
    fireEvent.keyDown(canvas().getByRole("slider", { name: tc.blur }), { key: "ArrowRight" });
    type(field, "80");
    await settle();
    expect(calls).toEqual([
      { background: { kind: "blur", amount: 0.26 }, phase: "commit" },
      { background: { kind: "blur", amount: 0.8 }, phase: "commit" },
    ]);
  });

  it("lists the project's images and picks one", async () => {
    show({ kind: "image", media: "img" });
    const picker = within(canvas().getByRole("group", { name: tc.image }));
    const options = picker.getAllByRole("button");
    expect(options.map((option) => option.textContent)).toEqual(["img.file", "tall.file"]);
    expect(options[0]?.getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(picker.getByRole("button", { name: "img.file" }));
    fireEvent.click(picker.getByRole("button", { name: "tall.file" }));
    await settle();
    expect(calls).toEqual([{ background: { kind: "image", media: "tall" }, phase: "commit" }]);
  });

  it("turns the Image kind off when the project has no image", () => {
    show(
      { kind: "color", color: "#000000ff" },
      MEDIA.filter((item) => item.kind !== "image"),
    );
    expect(kind(tc.kinds.image).disabled).toBe(true);
    expect(canvas().getByText(tc.noImages)).toBeTruthy();
  });
});
