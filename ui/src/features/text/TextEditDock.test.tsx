import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, type MockInstance, vi } from "vitest";

import { mockCommands } from "@/bindings";
import { isTextEntry } from "@/features/editor/shortcuts";
import { clip, projectState, track } from "@/features/inspector/testProject";
import { t } from "@/i18n";
import { useProjectStore } from "@/stores/projectStore";

import { closeTextEditor, openTextEditor, textEditStore } from "./textEditStore";
import { TextEditDock } from "./TextEditDock";
import { textSource } from "./testStyle";

let log: string[];
let frames: FrameRequestCallback[];
let hasFocus: MockInstance<() => boolean>;

function nextFrame() {
  const due = frames;
  frames = [];
  for (const callback of due) callback(0);
}

const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));

function show(content = "Hello", locked = false) {
  const title = clip("t1", { source: textSource(content), audio: null, sourceDuration: null });
  useProjectStore.setState({ state: projectState([track("titles", "text", [title], locked)]) });
  render(<TextEditDock />);
  act(() => openTextEditor("t1"));
  return screen.getByRole<HTMLTextAreaElement>("textbox", { name: t.text.editor });
}

const type = (field: HTMLElement, value: string) => fireEvent.change(field, { target: { value } });

beforeEach(() => {
  log = [];
  frames = [];
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => frames.push(callback));
  vi.stubGlobal("cancelAnimationFrame", () => undefined);
  hasFocus = vi.spyOn(document, "hasFocus").mockReturnValue(true);
  mockCommands({
    setText: ({ content, phase }) => (log.push(`${phase} ${content}`), null),
    cancelGesture: () => (log.push("cancel"), null),
  });
});

afterEach(() => {
  act(closeTextEditor);
  useProjectStore.setState({ state: null });
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("TextEditDock (F2.02, F2.03)", () => {
  it("is closed until a title is opened, then shows its content focused", () => {
    useProjectStore.setState({ state: projectState([]) });
    const { unmount } = render(<TextEditDock />);
    expect(screen.queryByRole("textbox")).toBeNull();
    unmount();
    const field = show("Line one\nLine two");
    expect(field.value).toBe("Line one\nLine two");
    expect(document.activeElement).toBe(field);
    // The global shortcuts ignore key presses in it.
    expect(isTextEntry(field)).toBe(true);
  });

  it("selects a new title's placeholder", () => {
    const title = clip("t1", { source: textSource(t.text.placeholder), audio: null });
    useProjectStore.setState({ state: projectState([track("titles", "text", [title])]) });
    render(<TextEditDock />);
    act(() => openTextEditor("t1", { selectAll: true }));
    const field = screen.getByRole<HTMLTextAreaElement>("textbox");
    expect([field.selectionStart, field.selectionEnd]).toEqual([0, t.text.placeholder.length]);
  });

  it("sends typing as updates, at most one per frame, and commits once on blur", async () => {
    const field = show();
    type(field, "Hello w");
    type(field, "Hello wo");
    nextFrame();
    await settle();
    expect(field.value).toBe("Hello wo");
    fireEvent.blur(field);
    await settle();
    expect(log).toEqual(["update Hello wo", "commit Hello wo"]);
    expect(textEditStore.getState().clip).toBeNull();
    expect(screen.queryByRole("textbox")).toBeNull();
  });

  it("keeps Enter as a line break and commits on Ctrl+Enter", async () => {
    const field = show();
    fireEvent.keyDown(field, { key: "Enter" });
    expect(textEditStore.getState().clip).toBe("t1");
    type(field, "Hello\nworld");
    fireEvent.keyDown(field, { key: "Enter", ctrlKey: true });
    await settle();
    expect(log).toEqual(["commit Hello\nworld"]);
    expect(textEditStore.getState().clip).toBeNull();
  });

  it("cancels on Escape: the text goes back and the dock closes", async () => {
    const field = show();
    type(field, "Oops");
    nextFrame();
    await settle();
    fireEvent.keyDown(field, { key: "Escape" });
    await settle();
    expect(log).toEqual(["update Oops", "cancel"]);
    expect(textEditStore.getState().clip).toBeNull();
  });

  it("leaves Enter and Escape to an IME while it composes", async () => {
    const field = show("");
    fireEvent.compositionStart(field);
    type(field, "ni");
    fireEvent.keyDown(field, { key: "Escape", isComposing: true });
    fireEvent.keyDown(field, { key: "Enter", ctrlKey: true, isComposing: true });
    nextFrame();
    await settle();
    expect(log).toEqual([]);
    expect(textEditStore.getState().clip).toBe("t1");
    type(field, "你");
    fireEvent.compositionEnd(field);
    nextFrame();
    await settle();
    expect(log).toEqual(["update 你"]);
  });

  it("stays open when the app loses focus, after committing", async () => {
    const field = show();
    hasFocus.mockReturnValue(false);
    type(field, "Hello!");
    fireEvent.blur(field);
    await settle();
    expect(log).toEqual(["commit Hello!"]);
    expect(textEditStore.getState().clip).toBe("t1");
  });

  it("is read-only on a locked track", () => {
    expect(show("Hi", true).disabled).toBe(true);
  });
});
