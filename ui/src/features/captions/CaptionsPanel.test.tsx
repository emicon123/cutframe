import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { mockCommands } from "@/bindings";
import { clip, projectState, S, track, visual } from "@/features/inspector/testProject";
import { textSource } from "@/features/text/testStyle";
import { t } from "@/i18n";
import { useProjectStore } from "@/stores/projectStore";
import { clearSelection, selectionStore, setSelection } from "@/stores/selectionStore";

import { CaptionsPanel } from "./CaptionsPanel";
import { useCaptionStore } from "./captionStore";

let calls: [string, unknown][];

const caption = (id: string, start: number, content: string) =>
  clip(id, {
    start,
    duration: S,
    source: textSource(content),
    audio: null,
    visual: visual(),
    sourceDuration: null,
  });

function show(locked = false) {
  const captions = [
    caption("a", 0, "Zażółć gęślą"),
    caption("b", 2 * S, "jaźń"),
    caption("c", 4 * S, "Koniec"),
  ];
  useProjectStore.setState({
    state: projectState([track("main", "video", []), track("cap", "caption", captions, locked)]),
  });
  render(<CaptionsPanel />);
}

const row = (n: number) => within(screen.getByRole("listitem", { name: t.captions.rowLabel(n) }));
const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));
const sent = (name: string) => calls.filter(([command]) => command === name).map(([, args]) => args);

beforeEach(() => {
  calls = [];
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  vi.stubGlobal("requestAnimationFrame", () => 0);
  vi.stubGlobal("cancelAnimationFrame", () => undefined);
  const record =
    <R,>(name: string, result: R) =>
    (args?: unknown): R => (calls.push([name, args]), result);
  mockCommands({
    trimClip: record("trimClip", null),
    splitCaption: record("splitCaption", "right"),
    mergeCaptions: record("mergeCaptions", "a"),
    deleteClips: record("deleteClips", null),
    setText: record("setText", null),
    setClipProperty: record("setClipProperty", null),
    cancelGesture: record("cancelGesture", null),
    seek: record("seek", 1),
    setPlaybackTarget: record("setPlaybackTarget", 1),
  });
});

afterEach(() => {
  act(() => clearSelection());
  useProjectStore.setState({ state: null });
  useCaptionStore.setState({ track: null, caret: null });
  vi.unstubAllGlobals();
});

describe("CaptionsPanel (F3.02)", () => {
  it("offers auto captions and import when the project has no caption track", () => {
    useProjectStore.setState({ state: projectState([track("main", "video", [])]) });
    render(<CaptionsPanel />);
    expect(screen.getByText(t.captions.empty)).toBeTruthy();
    expect(screen.getAllByRole("button", { name: t.captions.autoCaptions })).toHaveLength(2);
  });

  it("lists the captions in time order with their times and text", () => {
    show();
    expect(screen.getAllByRole("listitem")).toHaveLength(3);
    expect(row(1).getByLabelText<HTMLInputElement>(t.captions.startOf(1)).value).toBe("00:00:00:00");
    expect(row(2).getByLabelText<HTMLInputElement>(t.captions.endOf(2)).value).toBe("00:00:03:00");
    expect(row(1).getByLabelText<HTMLTextAreaElement>(t.captions.textOf(1)).value).toBe("Zażółć gęślą");
  });

  it("selects a row and moves the playhead to its start on click", async () => {
    show();
    fireEvent.pointerDown(screen.getByRole("listitem", { name: t.captions.rowLabel(2) }), { button: 0 });
    await settle();
    expect(selectionStore.getState().clips).toEqual(["b"]);
    expect(sent("seek")).toEqual([{ time: 2 * S, mode: "exact" }]);
  });

  it("sends a typed start as one trimClip commit in flicks", async () => {
    show();
    const start = row(2).getByLabelText(t.captions.startOf(2));
    fireEvent.change(start, { target: { value: "00:00:01:15" } });
    fireEvent.blur(start);
    await settle();
    expect(sent("trimClip")).toEqual([
      { clip: "b", edge: "start", time: 1.5 * S, ripple: false, phase: "commit" },
    ]);
  });

  it("edits the text as one setText commit on blur", async () => {
    show();
    const text = row(3).getByLabelText(t.captions.textOf(3));
    fireEvent.change(text, { target: { value: "Koniec filmu" } });
    fireEvent.blur(text);
    await settle();
    expect(sent("setText")).toEqual([{ clip: "c", content: "Koniec filmu", phase: "commit" }]);
  });

  it("splits at the caret as a UTF-8 byte offset", async () => {
    show();
    const text = row(1).getByLabelText<HTMLTextAreaElement>(t.captions.textOf(1));
    const split = row(1).getByRole("button", { name: t.captions.splitOf(1) });
    expect(split.hasAttribute("disabled")).toBe(true);
    text.setSelectionRange(7, 7);
    fireEvent.select(text);
    expect(useCaptionStore.getState().caret).toEqual({ clip: "a", at: 11 });
    fireEvent.click(split);
    await settle();
    expect(sent("splitCaption")).toEqual([{ clip: "a", at: 11 }]);
    expect(selectionStore.getState().clips).toEqual(["right"]);
  });

  it("splits with Ctrl+Shift+Enter in the text field", async () => {
    show();
    const text = row(1).getByLabelText<HTMLTextAreaElement>(t.captions.textOf(1));
    text.setSelectionRange(2, 2);
    fireEvent.keyUp(text, { key: "ArrowRight" });
    fireEvent.keyDown(text, { key: "Enter", ctrlKey: true, shiftKey: true });
    await settle();
    expect(sent("splitCaption")).toEqual([{ clip: "a", at: 2 }]);
  });

  it("merges a row with the next one, and consecutive selected rows", async () => {
    show();
    fireEvent.click(row(1).getByRole("button", { name: t.captions.mergeNextOf(1) }));
    await settle();
    act(() => setSelection(["a", "b", "c"]));
    fireEvent.keyDown(row(2).getByLabelText(t.captions.textOf(2)), { key: "m", ctrlKey: true });
    await settle();
    expect(sent("mergeCaptions")).toEqual([{ clips: ["a", "b"] }, { clips: ["a", "b", "c"] }]);
  });

  it("cannot merge the last row", () => {
    show();
    expect(
      row(3)
        .getByRole("button", { name: t.captions.mergeNextOf(3) })
        .hasAttribute("disabled"),
    ).toBe(true);
  });

  it("deletes a caption without closing the gap", async () => {
    show();
    fireEvent.click(row(2).getByRole("button", { name: t.captions.deleteOf(2) }));
    await settle();
    expect(sent("deleteClips")).toEqual([{ clips: ["b"], ripple: false }]);
  });

  it("disables every edit on a locked track", () => {
    show(true);
    expect(screen.getByText(t.captions.locked)).toBeTruthy();
    expect(row(1).getByLabelText(t.captions.textOf(1)).hasAttribute("disabled")).toBe(true);
    expect(
      row(1)
        .getByRole("button", { name: t.captions.deleteOf(1) })
        .hasAttribute("disabled"),
    ).toBe(true);
  });
});
