import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";

import {
  type EffectInfo_Serialize,
  type EffectKind,
  mockCommands,
  type Preferences_Deserialize,
  type Preferences_Serialize,
} from "@/bindings";
import { usePreferencesStore } from "@/features/preferences/preferencesStore";
import { t } from "@/i18n";
import { selectionStore } from "@/stores/selectionStore";

import { registerEffectDropZone, type EffectDrag } from "./effectDragStore";
import { LIBRARY_MIME } from "./effects";
import { LibraryPanel } from "./LibraryPanel";
import { useLibraryStore } from "./libraryStore";

let calls: [string, unknown][];

function effect(
  id: string,
  kind: EffectKind,
  category: string,
  name: Record<string, string>,
  tags: Record<string, string[]> = {},
  slots: EffectInfo_Serialize["slots"] = [],
): EffectInfo_Serialize {
  return {
    id,
    version: 1,
    kind,
    category,
    name,
    description: null,
    tags,
    params: [],
    preview: null,
    defaultDuration: null,
    looping: false,
    textOnly: false,
    matte: false,
    faces: false,
    slots,
    hidden: false,
  };
}

const EFFECTS: EffectInfo_Serialize[] = [
  effect("warm-film", "filter", "warm", { en: "Warm film" }, { en: ["vintage", "soft"] }),
  effect("gaussian-blur", "effect", "blur", { en: "Blur" }, { en: ["soft"] }),
  effect("old-tv", "filter", "vintage", { en: "Old TV" }),
  effect("fade-in", "animation", "fade", { en: "Fade in" }, {}, ["in"]),
  effect("adjust", "adjust", "adjust", { en: "Adjust" }),
];

const PREFERENCES: Preferences_Serialize = {
  schemaVersion: 6,
  autosaveInterval: null,
  defaultImageDuration: 3_528_000_000,
  defaultTransitionDuration: 352_800_000,
  language: "en",
  cacheDir: null,
  favoriteEffects: [],
  recordingInput: null,
  recordingChannel: "mix",
  recordingCountdown: true,
  recordingTimelineSound: true,
  recordingLatency: 0,
  recordingPlayTimeline: true,
  useProxies: true,
  autoProxies: true,
  autoRenderCache: true,
  videoCacheLimitGb: 20,
};

const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));

const saved = () => calls.filter(([name]) => name === "setPreferences").map(([, args]) => args);

beforeEach(() => {
  calls = [];
  useLibraryStore.setState({ effects: null, status: "idle" });
  usePreferencesStore.setState({ preferences: { ...PREFERENCES }, cacheInfo: null });
  selectionStore.setState({ clips: [], gap: null, cut: null });
  mockCommands({
    listEffects: () => EFFECTS,
    setPreferences: (args: { preferences: Preferences_Deserialize }) => {
      calls.push(["setPreferences", args]);
      return args.preferences as Preferences_Serialize;
    },
  });
});

describe("LibraryPanel (F2.44–F2.46)", () => {
  it("lists the packages of the first kind and switches tabs", async () => {
    render(<LibraryPanel />);
    expect(await screen.findByText("Warm film")).toBeTruthy();
    expect(screen.getByText("Old TV")).toBeTruthy();
    expect(screen.queryByText("Blur")).toBeNull();

    fireEvent.click(screen.getByRole("tab", { name: t.library.kinds.effect }));
    expect(screen.getByText("Blur")).toBeTruthy();
    expect(screen.queryByText("Warm film")).toBeNull();
  });

  it("narrows by a tag and says when nothing matches", async () => {
    render(<LibraryPanel />);
    await screen.findByText("Warm film");
    const search = screen.getByRole("searchbox", { name: t.library.search });
    fireEvent.change(search, { target: { value: "vintage" } });
    expect(screen.getByText("Warm film")).toBeTruthy();
    expect(screen.queryByText("Old TV")).toBeNull();

    fireEvent.change(search, { target: { value: "nothing-like-this" } });
    expect(screen.getByText(t.library.noMatches)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: t.library.clearFilters }));
    expect(screen.getByText("Warm film")).toBeTruthy();
  });

  it("stars a package in preferences and shows favourites only", async () => {
    render(<LibraryPanel />);
    fireEvent.click(await screen.findByRole("button", { name: t.library.addFavorite("Warm film") }));
    await settle();
    expect(saved()[0]).toEqual({
      preferences: { ...PREFERENCES, favoriteEffects: ["warm-film"] },
    });
    expect(screen.getByRole("button", { name: t.library.removeFavorite("Warm film") })).toBeTruthy();

    fireEvent.click(screen.getByRole("tab", { name: t.library.kinds.effect }));
    fireEvent.click(screen.getByRole("button", { name: t.library.favouritesOnly }));
    expect(screen.getByText(t.library.noMatches)).toBeTruthy();
  });

  it("puts the typed payload on a drag", async () => {
    render(<LibraryPanel />);
    fireEvent.click(await screen.findByRole("tab", { name: t.library.kinds.animation }));
    const tile = await screen.findByTitle(t.library.dragHint("Fade in"));
    const data = new Map<string, string>();
    fireEvent.dragStart(tile, {
      dataTransfer: {
        effectAllowed: "none",
        setData: (type: string, value: string) => void data.set(type, value),
        getData: (type: string) => data.get(type) ?? "",
      },
    });
    expect(JSON.parse(data.get(LIBRARY_MIME) ?? "null")).toEqual({
      kind: "animation",
      effectId: "fade-in",
    });
  });

  it("adds an effect to the selection on click and drags it with the pointer (task 0570)", async () => {
    selectionStore.setState({ clips: ["clip-1"], gap: null });
    mockCommands({
      listEffects: () => EFFECTS,
      addEffect: (args) => {
        calls.push(["addEffect", args]);
        return null;
      },
    });
    render(<LibraryPanel />);
    fireEvent.click(await screen.findByRole("tab", { name: t.library.kinds.effect }));
    fireEvent.click(await screen.findByRole("button", { name: t.library.applyToSelection("Blur") }));
    await settle();
    expect(calls).toContainEqual([
      "addEffect",
      { clips: ["clip-1"], effect: "gaussian-blur", settings: null, index: null },
    ]);

    act(() => selectionStore.setState({ clips: [], gap: null }));
    const dropped: EffectDrag[] = [];
    const unregister = registerEffectDropZone((drag) => (dropped.push(drag), true));
    const tile = screen.getByTestId("library-tile-gaussian-blur");
    expect(tile.getAttribute("title")).toBe(t.library.effectDragHint("Blur"));
    tile.setPointerCapture = () => undefined;
    fireEvent.pointerDown(tile, { button: 0, clientX: 10, clientY: 10, pointerId: 1 });
    fireEvent.pointerMove(tile, { buttons: 1, clientX: 200, clientY: 300, pointerId: 1 });
    fireEvent.pointerUp(tile, { clientX: 200, clientY: 300, pointerId: 1 });
    unregister();
    expect(dropped).toEqual([{ kind: "effect", effectId: "gaussian-blur", name: "Blur", x: 200, y: 300 }]);
  });

  it("applies an animation to the selection on click", async () => {
    selectionStore.setState({ clips: ["clip-1", "clip-2"], gap: null });
    mockCommands({
      listEffects: () => EFFECTS,
      setClipAnimation: (args) => {
        calls.push(["setClipAnimation", args]);
        return null;
      },
    });
    render(<LibraryPanel />);
    fireEvent.click(await screen.findByRole("tab", { name: t.library.kinds.animation }));
    fireEvent.click(await screen.findByRole("button", { name: t.library.applyToSelection("Fade in") }));
    await settle();
    expect(calls).toContainEqual([
      "setClipAnimation",
      { clips: ["clip-1", "clip-2"], slot: "in", effect: "fade-in", duration: null },
    ]);
  });

  it("applies a filter to the selection on click (task 0540)", async () => {
    selectionStore.setState({ clips: ["clip-1"], gap: null });
    mockCommands({
      listEffects: () => EFFECTS,
      addEffect: (args) => {
        calls.push(["addEffect", args]);
        return null;
      },
    });
    render(<LibraryPanel />);
    fireEvent.click(await screen.findByRole("button", { name: t.library.applyToSelection("Old TV") }));
    await settle();
    expect(calls).toContainEqual([
      "addEffect",
      { clips: ["clip-1"], effect: "old-tv", settings: null, index: null },
    ]);
  });

  it("puts a transition on the selected cut on click, and drags it with the pointer (task 0550)", async () => {
    const withTransition = [...EFFECTS, effect("cross-dissolve", "transition", "basic", { en: "Dissolve" })];
    selectionStore.setState({ clips: [], gap: null, cut: { clip: "clip-1" } });
    mockCommands({
      listEffects: () => withTransition,
      setTransition: (args) => {
        calls.push(["setTransition", args]);
        return null;
      },
    });
    const dropped: EffectDrag[] = [];
    const unregister = registerEffectDropZone((drag) => (dropped.push(drag), true));
    render(<LibraryPanel />);
    fireEvent.click(await screen.findByRole("tab", { name: t.library.kinds.transition }));
    fireEvent.click(await screen.findByRole("button", { name: t.library.applyToCut("Dissolve") }));
    await settle();
    expect(calls).toContainEqual([
      "setTransition",
      { clips: ["clip-1"], effect: "cross-dissolve", duration: null, params: null },
    ]);

    const tile = screen.getByTestId("library-tile-cross-dissolve");
    expect(tile.getAttribute("draggable")).toBe("false");
    tile.setPointerCapture = () => undefined;
    fireEvent.pointerDown(tile, { button: 0, clientX: 10, clientY: 10, pointerId: 1 });
    fireEvent.pointerMove(tile, { buttons: 1, clientX: 200, clientY: 300, pointerId: 1 });
    fireEvent.pointerUp(tile, { clientX: 200, clientY: 300, pointerId: 1 });
    unregister();
    expect(dropped).toEqual([
      { kind: "transition", effectId: "cross-dissolve", name: "Dissolve", x: 200, y: 300 },
    ]);
  });

  it("drags a filter tile with the pointer to a drop zone", async () => {
    const dropped: EffectDrag[] = [];
    const unregister = registerEffectDropZone((drag) => (dropped.push(drag), true));
    render(<LibraryPanel />);
    const tile = await screen.findByTestId("library-tile-warm-film");
    expect(tile.getAttribute("draggable")).toBe("false");
    tile.setPointerCapture = () => undefined;
    fireEvent.pointerDown(tile, { button: 0, clientX: 10, clientY: 10, pointerId: 1 });
    fireEvent.pointerMove(tile, { buttons: 1, clientX: 40, clientY: 30, pointerId: 1 });
    fireEvent.pointerMove(tile, { buttons: 1, clientX: 200, clientY: 300, pointerId: 1 });
    fireEvent.pointerUp(tile, { clientX: 200, clientY: 300, pointerId: 1 });
    unregister();
    expect(dropped).toEqual([{ kind: "filter", effectId: "warm-film", name: "Warm film", x: 200, y: 300 }]);
  });
});
