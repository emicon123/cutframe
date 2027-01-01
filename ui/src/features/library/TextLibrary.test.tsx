import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type EffectInfo_Serialize, mockCommands, type TextPreset } from "@/bindings";
import { clip, projectState, track, visual } from "@/features/inspector/testProject";
import { TEXT_PRESETS, TEXT_TEMPLATES } from "@/features/text/presets";
import { textEditStore } from "@/features/text/textEditStore";
import { resetTextPresets } from "@/features/text/textPresetStore";
import { TEXT_STYLE, textSource } from "@/features/text/testStyle";
import { locale, t } from "@/i18n";
import { confirmDialog } from "@/lib/dialogs";
import { playheadStore } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { selectionStore, setSelection } from "@/stores/selectionStore";

import { localized } from "./effects";
import { LibraryPanel } from "./LibraryPanel";
import { useLibraryStore } from "./libraryStore";
import { matchesQuery } from "./TextLibrary";

vi.mock("@/lib/dialogs", () => ({ confirmDialog: vi.fn(() => Promise.resolve(true)) }));

let calls: [string, unknown][];
let presets: TextPreset[];

const EFFECTS: EffectInfo_Serialize[] = [
  {
    id: "fade-in",
    version: 1,
    kind: "animation",
    category: "fade",
    name: { en: "Fade in" },
    description: null,
    tags: {},
    params: [],
    preview: null,
    defaultDuration: null,
    looping: false,
    textOnly: false,
    matte: false,
    faces: false,
    slots: ["in"],
    hidden: false,
  },
];
const TYPEWRITER: EffectInfo_Serialize = {
  ...(EFFECTS[0] as EffectInfo_Serialize),
  id: "typewriter",
  category: "text",
  name: { en: "Typewriter" },
  textOnly: true,
  matte: false,
  faces: false,
};

const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));
const tl = t.library.text;

/** The bundled entry with `id`; a missing one fails the test. */
function byId<T extends { id: string }>(list: readonly T[], id: T["id"]): T {
  const entry = list.find((item) => item.id === id);
  if (!entry) throw new Error(`no bundled entry "${id}"`);
  return entry;
}

function show(titleSelected: boolean) {
  const title = clip("title", { source: textSource("Hi"), audio: null });
  const video = clip("video", { visual: visual() });
  useProjectStore.setState({
    state: projectState([track("titles", "text", [title]), track("main", "video", [video])]),
  });
  act(() => setSelection(titleSelected ? ["title", "video"] : []));
  render(<LibraryPanel />);
}

const openTextTab = async () => {
  fireEvent.click(await screen.findByRole("tab", { name: t.library.kinds.text }));
};

beforeEach(() => {
  calls = [];
  presets = [{ id: "p1", name: "Mine", style: TEXT_STYLE }];
  resetTextPresets();
  textEditStore.setState({ clip: null, selectAll: false });
  playheadStore.setState({ time: 1234 });
  useLibraryStore.setState({ effects: EFFECTS, status: "ready" });
  mockCommands({
    setTextStyle: (args) => (calls.push(["setTextStyle", args]), null),
    addClips: (args) => (calls.push(["addClips", args]), ["new"]),
    addTextTemplate: (args) => (calls.push(["addTextTemplate", args]), "tpl"),
    listTextPresets: () => presets,
    deleteTextPreset: ({ id }) => ((presets = presets.filter((p) => p.id !== id)), presets),
    setClipAnimation: (args) => (calls.push(["setClipAnimation", args]), null),
  });
});

afterEach(() => {
  selectionStore.setState({ clips: [], gap: null, cut: null });
  useProjectStore.setState({ state: null });
});

describe("Library Text tab (F2.16, F2.17, F2.19)", () => {
  it("is a tab after the effect kinds with Templates, Styles and My styles", async () => {
    show(false);
    await openTextTab();
    expect(screen.getByRole("button", { name: tl.templates }).getAttribute("aria-pressed")).toBe("true");
    for (const template of TEXT_TEMPLATES)
      expect(screen.getByTestId(`text-template-${template.id}`)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: tl.styles }));
    for (const preset of TEXT_PRESETS) expect(screen.getByTestId(`text-style-${preset.id}`)).toBeTruthy();
  });

  it("applies a style to the selected titles only, as a preset", async () => {
    show(true);
    await openTextTab();
    fireEvent.click(screen.getByRole("button", { name: tl.styles }));
    const neon = byId(TEXT_PRESETS, "neon");
    const name = localized(neon.name, locale);
    fireEvent.click(screen.getByRole("button", { name: tl.applyStyle(name) }));
    await settle();
    expect(calls).toEqual([
      ["setTextStyle", { clips: ["title"], value: { key: "preset", value: neon.style }, phase: "commit" }],
    ]);
  });

  it("adds a styled title at the playhead when no title is selected", async () => {
    show(false);
    await openTextTab();
    fireEvent.click(screen.getByRole("button", { name: tl.styles }));
    const classic = byId(TEXT_PRESETS, "classic");
    fireEvent.click(screen.getByRole("button", { name: tl.addStyled(localized(classic.name, locale)) }));
    await settle();
    expect(calls).toEqual([
      [
        "addClips",
        {
          sources: [{ kind: "text", content: t.text.placeholder, style: classic.style }],
          placement: { kind: "overlay", at: 1234 },
        },
      ],
    ]);
    expect(textEditStore.getState()).toEqual({ clip: "new", selectAll: true });
  });

  it("adds a template with its text, animations and position, then opens the editor", async () => {
    show(false);
    await openTextTab();
    const template = byId(TEXT_TEMPLATES, "lowerThird");
    fireEvent.click(screen.getByTestId("text-template-lowerThird"));
    await settle();
    expect(calls).toEqual([
      [
        "addTextTemplate",
        {
          template: {
            content: localized(template.text, locale),
            style: template.style,
            animations: [
              { slot: "in", effect: "slide-in-left" },
              { slot: "out", effect: "slide-out-left" },
            ],
            position: { x: -0.25, y: 0.32 },
          },
          at: 1234,
        },
      ],
    ]);
    expect(selectionStore.getState().clips).toEqual(["tpl"]);
    expect(textEditStore.getState()).toEqual({ clip: "tpl", selectAll: true });
  });

  it("lists own styles, applies one and deletes it after confirming", async () => {
    show(true);
    await openTextTab();
    fireEvent.click(screen.getByRole("button", { name: tl.myStyles }));
    fireEvent.click(await screen.findByRole("button", { name: tl.applyStyle("Mine") }));
    await settle();
    expect(calls[0]?.[0]).toBe("setTextStyle");
    fireEvent.click(screen.getByRole("button", { name: tl.deleteStyle("Mine") }));
    await settle();
    expect(confirmDialog).toHaveBeenCalledWith(tl.confirmDelete("Mine"), { kind: "warning" });
    expect(await screen.findByText(tl.noOwnStyles)).toBeTruthy();
  });

  it("filters by the search box on localised names", async () => {
    show(false);
    await openTextTab();
    fireEvent.change(screen.getByRole("searchbox", { name: tl.search }), {
      target: { value: localized(byId(TEXT_TEMPLATES, "arcBadge").name, locale) },
    });
    expect(screen.getByTestId("text-template-arcBadge")).toBeTruthy();
    expect(screen.queryByTestId("text-template-bigTitle")).toBeNull();
    expect(matchesQuery("Big title", "big  TI")).toBe(true);
    expect(matchesQuery("Big title", "small")).toBe(false);
  });

  it("applies a text reveal animation (textOnly) only with a title selected (F2.20)", async () => {
    useLibraryStore.setState({ effects: [...EFFECTS, TYPEWRITER], status: "ready" });
    const title = clip("title", { source: textSource("Hi"), audio: null });
    const video = clip("video", { visual: visual() });
    useProjectStore.setState({
      state: projectState([track("titles", "text", [title]), track("main", "video", [video])]),
    });
    act(() => setSelection(["video"]));
    render(<LibraryPanel />);
    fireEvent.click(await screen.findByRole("tab", { name: t.library.kinds.animation }));
    expect(screen.getByTestId("library-tile-typewriter").getAttribute("role")).toBeNull();
    act(() => setSelection(["video", "title"]));
    fireEvent.click(screen.getByTestId("library-tile-typewriter"));
    expect(calls).toEqual([
      ["setClipAnimation", { clips: ["video", "title"], slot: "in", effect: "typewriter", duration: null }],
    ]);
  });
});
