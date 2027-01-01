import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type CaptionWord, mockCommands } from "@/bindings";
import { useCaptionStore } from "@/features/captions/captionStore";
import { CAPTION_PRESETS, presetStyle } from "@/features/captions/presets";
import { localized } from "@/features/library/effects";
import { resetFonts } from "@/features/text/fonts";
import { TEXT_STYLE, textSource } from "@/features/text/testStyle";
import { locale, t } from "@/i18n";
import { useProjectStore } from "@/stores/projectStore";
import { clearSelection, setSelection } from "@/stores/selectionStore";

import { Inspector } from "./Inspector";
import { clip, projectState, S, track, visual } from "./testProject";

let calls: [string, unknown][];

const WORDS: CaptionWord[] = [{ start: 0, end: S / 2, byteStart: 0, byteEnd: 5 }];

const caption = (id: string, start: number, words: CaptionWord[] = []) =>
  clip(id, {
    start,
    duration: S,
    source: { ...textSource(`Line ${id}`), words } as ReturnType<typeof textSource>,
    audio: null,
    visual: visual(),
    sourceDuration: null,
  });

function show(selected: string[], words = false) {
  const captions = [caption("a", 0, words ? WORDS : []), caption("b", S), caption("c", 2 * S)];
  useProjectStore.setState({
    state: projectState([track("main", "video", []), track("cap", "caption", captions)]),
  });
  act(() => setSelection(selected));
  render(<Inspector />);
}

const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));
const section = (name: string) => within(screen.getByRole("region", { name }));
const styleCalls = () => calls.filter(([name]) => name === "setTextStyle").map(([, args]) => args);
const tc = t.captions;

beforeEach(() => {
  calls = [];
  resetFonts();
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
  mockCommands({
    setTextStyle: (args) => (calls.push(["setTextStyle", args]), null),
    listFonts: () => [],
    cancelGesture: () => null,
  });
});

afterEach(() => {
  act(() => clearSelection());
  useProjectStore.setState({ state: null });
  useCaptionStore.setState({ applyToAll: true });
  vi.unstubAllGlobals();
});

describe("Caption inspector (F3.03, F3.04)", () => {
  it("styles every caption of the track while Apply to all is on", async () => {
    show(["b"]);
    fireEvent.click(screen.getByRole("button", { name: t.inspector.text.font.italic }));
    await settle();
    expect(styleCalls()).toEqual([
      { clips: ["a", "b", "c"], value: { key: "italic", value: true }, phase: "commit" },
    ]);
  });

  it("styles only the selected caption once the switch is off", async () => {
    show(["b"]);
    fireEvent.click(section(tc.inspector.title).getByLabelText(tc.inspector.applyToAll));
    fireEvent.click(screen.getByRole("button", { name: t.inspector.text.font.italic }));
    await settle();
    expect(styleCalls()).toEqual([{ clips: ["b"], value: { key: "italic", value: true }, phase: "commit" }]);
  });

  it("applies a preset as the whole style of every caption, in one call", async () => {
    show(["a"]);
    const preset = CAPTION_PRESETS.find((p) => p.id === "boldOutline");
    const name = localized(preset?.name ?? {}, locale);
    expect(name).not.toBe("");
    fireEvent.click(screen.getByRole("button", { name: tc.presets.apply(name) }));
    await settle();
    expect(styleCalls()).toEqual([
      { clips: ["a", "b", "c"], value: { key: "style", value: presetStyle("boldOutline") }, phase: "commit" },
    ]);
  });

  it("switches the karaoke highlight on as a Highlight value", async () => {
    show(["a"], true);
    const highlight = section(tc.highlight.title);
    expect(highlight.queryByText(tc.highlight.noWords)).toBeNull();
    fireEvent.click(highlight.getByLabelText(tc.highlight.enabled));
    await settle();
    expect(styleCalls()).toEqual([
      {
        clips: ["a", "b", "c"],
        value: { key: "highlight", value: { ...TEXT_STYLE.highlight, enabled: true } },
        phase: "commit",
      },
    ]);
  });

  it("says when the captions have no word timings", () => {
    show(["b"]);
    expect(section(tc.highlight.title).getByText(tc.highlight.noWords)).toBeTruthy();
  });
});
