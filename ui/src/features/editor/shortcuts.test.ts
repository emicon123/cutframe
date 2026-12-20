import { afterEach, describe, expect, it, vi } from "vitest";

import { mockCommands } from "@/bindings";
import { setPlatform } from "@/lib/platform";
import { usePreviewStore } from "@/features/preview/previewStore";
import { playheadStore } from "@/stores/playheadStore";
import { type ProjectState, useProjectStore } from "@/stores/projectStore";
import { selectionStore } from "@/stores/selectionStore";
import { useUiStore } from "@/stores/uiStore";

import { type Action, actionContext } from "./actions";

const setFullscreen = vi.fn<(on: boolean) => Promise<void>>(() => Promise.resolve());
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ setFullscreen }) }));
import {
  findShortcut,
  handleShortcut,
  isInLocalScope,
  isInOverlay,
  isTextEntry,
  type KeyInput,
} from "./shortcuts";

const key = (k: string, mods: Partial<KeyInput> = {}): KeyInput => ({
  key: k,
  ctrlKey: false,
  metaKey: false,
  shiftKey: false,
  altKey: false,
  ...mods,
});

const press = (k: string, mods: Partial<KeyInput> = {}, target: EventTarget = document.body) => {
  const event = new KeyboardEvent("keydown", { key: k, cancelable: true, ...mods });
  Object.defineProperty(event, "target", { value: target });
  return event;
};

describe("findShortcut", () => {
  it("distinguishes undo and redo by Shift", () => {
    expect(findShortcut(key("z", { ctrlKey: true }))?.id).toBe("undo");
    expect(findShortcut(key("Z", { ctrlKey: true, shiftKey: true }))?.id).toBe("redo");
    expect(findShortcut(key("y", { ctrlKey: true }))?.id).toBe("redo");
  });

  it("on Windows also accepts the Windows key as Ctrl and ignores Alt combinations", () => {
    expect(findShortcut(key("z", { metaKey: true }))?.id).toBe("undo");
    expect(findShortcut(key("z", { ctrlKey: true, altKey: true }))).toBeUndefined();
  });

  it("adds text with T and edits the selected title with Enter (F2.01, F2.02)", () => {
    expect(findShortcut(key("t"))?.id).toBe("add-text");
    expect(findShortcut(key("T"))?.id).toBe("add-text");
    expect(findShortcut(key("Enter"))?.id).toBe("edit-text");
    expect(findShortcut(key("t", { ctrlKey: true }))).toBeUndefined();
  });

  it("finds the file shortcuts", () => {
    expect(findShortcut(key("n", { ctrlKey: true }))?.id).toBe("new-project");
    expect(findShortcut(key("o", { ctrlKey: true }))?.id).toBe("open-project");
    expect(findShortcut(key("s", { ctrlKey: true }))?.id).toBe("save");
    expect(findShortcut(key("S", { ctrlKey: true, shiftKey: true }))?.id).toBe("save-as");
  });

  it("opens the export dialog with Ctrl+E", () => {
    expect(findShortcut(key("e", { ctrlKey: true }))?.id).toBe("export");
    expect(findShortcut(key("e"))).toBeUndefined();
  });

  it("opens the import dialog with Ctrl+I", () => {
    expect(findShortcut(key("i", { ctrlKey: true }))?.id).toBe("import-media");
    expect(findShortcut(key("I", { ctrlKey: true, shiftKey: true }))).toBeUndefined();
  });

  it("finds the timeline edit shortcuts", () => {
    expect(findShortcut(key("b", { ctrlKey: true }))?.id).toBe("split");
    expect(findShortcut(key("Delete"))?.id).toBe("delete");
    expect(findShortcut(key("Delete", { shiftKey: true }))?.id).toBe("ripple-delete");
    expect(findShortcut(key("q"))?.id).toBe("trim-left");
    expect(findShortcut(key("W"))?.id).toBe("trim-right");
    expect(findShortcut(key("x", { ctrlKey: true }))?.id).toBe("cut");
    expect(findShortcut(key("c", { ctrlKey: true }))?.id).toBe("copy");
    expect(findShortcut(key("v", { ctrlKey: true }))?.id).toBe("paste");
    expect(findShortcut(key("F", { shiftKey: true }))?.id).toBe("freeze-frame");
    expect(findShortcut(key("f"))?.id).toBe("full-screen");
    expect(findShortcut(key("d", { ctrlKey: true }))?.id).toBe("duplicate");
    expect(findShortcut(key("q", { ctrlKey: true }))).toBeUndefined();
  });

  it("finds the navigation and zoom shortcuts (F1.54, F1.32)", () => {
    expect(findShortcut(key("ArrowLeft"))?.id).toBe("frame-back");
    expect(findShortcut(key("ArrowRight"))?.id).toBe("frame-forward");
    expect(findShortcut(key("ArrowLeft", { shiftKey: true }))?.id).toBe("frame-back-10");
    expect(findShortcut(key("ArrowRight", { shiftKey: true }))?.id).toBe("frame-forward-10");
    expect(findShortcut(key("ArrowUp"))?.id).toBe("previous-edit");
    expect(findShortcut(key("ArrowDown"))?.id).toBe("next-edit");
    expect(findShortcut(key("Home"))?.id).toBe("go-to-start");
    expect(findShortcut(key("End"))?.id).toBe("go-to-end");
    expect(findShortcut(key("+", { shiftKey: true }))?.id).toBe("zoom-in");
    expect(findShortcut(key("="))?.id).toBe("zoom-in");
    expect(findShortcut(key("-"))?.id).toBe("zoom-out");
    expect(findShortcut(key("Z", { shiftKey: true }))?.id).toBe("zoom-to-fit");
    expect(findShortcut(key("ArrowLeft", { ctrlKey: true }))).toBeUndefined();
  });

  it("finds the transport shortcuts (playback design §2)", () => {
    expect(findShortcut(key(" "))?.id).toBe("play-pause");
    expect(findShortcut(key(" ", { shiftKey: true }))?.id).toBe("play-from-start");
    expect(findShortcut(key("j"))?.id).toBe("shuttle-reverse");
    expect(findShortcut(key("K"))?.id).toBe("shuttle-pause");
    expect(findShortcut(key("l"))?.id).toBe("shuttle-forward");
    expect(findShortcut(key(" ", { ctrlKey: true }))).toBeUndefined();
  });

  it("ignores plain keys", () => {
    expect(findShortcut(key("z"))).toBeUndefined();
  });

  it("opens the shortcut reference with ? and Ctrl+/, with or without Shift", () => {
    expect(findShortcut(key("?", { shiftKey: true }))?.id).toBe("keyboard-shortcuts");
    expect(findShortcut(key("?"))?.id).toBe("keyboard-shortcuts");
    expect(findShortcut(key("/", { ctrlKey: true }))?.id).toBe("keyboard-shortcuts");
    expect(findShortcut(key("/", { ctrlKey: true, shiftKey: true }))?.id).toBe("keyboard-shortcuts");
    expect(findShortcut(key("/"))).toBeUndefined();
  });
});

describe("isTextEntry", () => {
  it("detects inputs and text areas", () => {
    expect(isTextEntry(document.createElement("input"))).toBe(true);
    expect(isTextEntry(document.createElement("textarea"))).toBe(true);
    expect(isTextEntry(document.createElement("div"))).toBe(false);
    expect(isTextEntry(null)).toBe(false);
  });
});

describe("handleShortcut", () => {
  const state = {
    history: { canUndo: false, canRedo: false, undoLabel: null, redoLabel: null, entries: [], current: 0 },
    project: { magnetic: false, tracks: [] },
  } as unknown as ProjectState;

  const fake = (overrides: Partial<Action>): Action & { run: ReturnType<typeof vi.fn> } =>
    ({
      id: "save",
      label: "Save",
      shortcuts: [{ key: "s", mod: true }],
      run: vi.fn(),
      ...overrides,
    }) as Action & { run: ReturnType<typeof vi.fn> };

  afterEach(() => {
    useProjectStore.setState({ state: null });
    useUiStore.setState({ shortcutsOpen: false });
  });

  it("runs an enabled action and blocks the WebView default", () => {
    const action = fake({});
    const event = press("s", { ctrlKey: true });
    handleShortcut(event, [action]);
    expect(action.run).toHaveBeenCalledOnce();
    expect(event.defaultPrevented).toBe(true);
  });

  it("does not run a disabled action", () => {
    useProjectStore.setState({ state });
    const action = fake({ enabled: (ctx) => ctx.canUndo });
    handleShortcut(press("s", { ctrlKey: true }), [action]);
    expect(action.run).not.toHaveBeenCalled();
  });

  it("ignores shortcuts in text fields but still blocks the default where asked", () => {
    const input = document.createElement("input");
    const plain = fake({});
    const blocking = fake({ blockDefault: true });

    const first = press("s", { ctrlKey: true }, input);
    handleShortcut(first, [plain]);
    expect(first.defaultPrevented).toBe(false);

    const second = press("s", { ctrlKey: true }, input);
    handleShortcut(second, [blocking]);
    expect(second.defaultPrevented).toBe(true);
    expect(plain.run).not.toHaveBeenCalled();
    expect(blocking.run).not.toHaveBeenCalled();
  });

  it("leaves an event alone that something already handled", () => {
    const action = fake({ shortcuts: [{ key: "Escape" }] });
    const event = press("Escape");
    event.preventDefault();
    handleShortcut(event, [action]);
    expect(action.run).not.toHaveBeenCalled();
  });

  it("selects every clip with Ctrl+A and deselects with Escape", () => {
    const colorClip = (id: string) => ({ id, source: { kind: "color", color: "#000000ff" } });
    useProjectStore.setState({
      state: {
        ...state,
        project: {
          tracks: [
            { id: "t1", locked: false, clips: [colorClip("a"), colorClip("b")] },
            { id: "t2", locked: true, clips: [colorClip("c")] },
          ],
          media: [],
        },
      } as unknown as ProjectState,
    });
    useUiStore.setState({ view: "editor" });
    handleShortcut(press("a", { ctrlKey: true }));
    expect(selectionStore.getState().clips).toEqual(["a", "b"]);
    handleShortcut(press("Escape"));
    expect(selectionStore.getState().clips).toEqual([]);
  });

  it("ignores timeline shortcuts while focus is in a panel with its own keys", () => {
    const panel = document.createElement("section");
    panel.dataset.shortcutScope = "media-bin";
    const button = document.createElement("button");
    panel.append(button);
    const timeline = fake({ shortcuts: [{ key: "Delete" }], scope: "timeline" });
    const global = fake({ shortcuts: [{ key: "Delete" }] });

    const inPanel = press("Delete", {}, button);
    handleShortcut(inPanel, [timeline]);
    expect(timeline.run).not.toHaveBeenCalled();
    expect(inPanel.defaultPrevented).toBe(false);

    handleShortcut(press("Delete", {}, button), [global]);
    expect(global.run).toHaveBeenCalledOnce();
    handleShortcut(press("Delete"), [timeline]);
    expect(timeline.run).toHaveBeenCalledOnce();
  });

  it("leaves the arrow keys to the media bin and to a focused slider", () => {
    const panel = document.createElement("section");
    panel.dataset.shortcutScope = "media-bin";
    const item = document.createElement("div");
    panel.append(item);
    useProjectStore.setState({
      state: {
        ...state,
        project: { duration: 705_600_000, settings: { frameRate: { num: 25, den: 1 } }, tracks: [] },
      } as unknown as ProjectState,
    });
    useUiStore.setState({ view: "editor" });
    playheadStore.setState({ time: 0 });
    mockCommands({ seek: () => 1, stepFrames: () => 1 });

    const inBin = press("ArrowRight", {}, item);
    handleShortcut(inBin);
    expect(inBin.defaultPrevented).toBe(false);
    expect(playheadStore.getState().time).toBe(0);

    const onSlider = press("ArrowRight");
    onSlider.preventDefault();
    handleShortcut(onSlider);
    expect(playheadStore.getState().time).toBe(0);

    handleShortcut(press("End"));
    expect(playheadStore.getState().time).toBeGreaterThan(0);
  });

  it("drives the engine's transport from Space, J/K/L, the arrows, Home and End", async () => {
    const frame = 705_600_000 / 25;
    useProjectStore.setState({
      state: {
        ...state,
        project: { duration: 100 * frame, settings: { frameRate: { num: 25, den: 1 } }, tracks: [] },
      } as unknown as ProjectState,
    });
    useUiStore.setState({ view: "editor" });
    playheadStore.setState({ time: 0 });
    const sent: string[] = [];
    mockCommands({
      togglePlayback: () => {
        sent.push("toggle");
        return null;
      },
      shuttle: ({ key }) => {
        sent.push(`shuttle ${key}`);
        return null;
      },
      stepFrames: ({ frames }) => {
        sent.push(`step ${frames}`);
        return sent.length;
      },
      seek: ({ time, mode }) => {
        sent.push(`seek ${mode} ${time}`);
        return sent.length;
      },
    });

    for (const [k, mods] of [
      [" ", {}],
      ["l", {}],
      ["j", {}],
      ["k", {}],
      ["ArrowRight", {}],
      ["ArrowLeft", { shiftKey: true }],
      ["Home", {}],
      ["End", {}],
    ] as const) {
      const event = press(k, mods);
      handleShortcut(event);
      expect(event.defaultPrevented).toBe(true);
    }
    await vi.waitFor(() =>
      expect(sent).toEqual([
        "toggle",
        "shuttle forward",
        "shuttle reverse",
        "shuttle pause",
        "step 1",
        "step -10",
        "seek exact 0",
        `seek exact ${99 * frame}`,
      ]),
    );
  });

  it("ignores Space while typing or in a dialog", () => {
    useUiStore.setState({ view: "editor" });
    const play = fake({ shortcuts: [{ key: " " }] });
    const dialog = document.createElement("div");
    dialog.setAttribute("role", "dialog");
    const inside = document.createElement("button");
    dialog.append(inside);
    const typing = press(" ", {}, document.createElement("input"));
    handleShortcut(typing, [play]);
    handleShortcut(press(" ", {}, inside), [play]);
    expect(play.run).not.toHaveBeenCalled();
    expect(typing.defaultPrevented).toBe(false);
  });

  it("does not trim with Q or W while typing", () => {
    const action = fake({ shortcuts: [{ key: "q" }], scope: "timeline" });
    handleShortcut(press("q", {}, document.createElement("input")), [action]);
    expect(action.run).not.toHaveBeenCalled();
  });

  it("opens the shortcut reference on ? from the registry", () => {
    handleShortcut(press("?", { shiftKey: true }));
    expect(useUiStore.getState().shortcutsOpen).toBe(true);
  });

  it("does not open the shortcut reference while typing ?", () => {
    handleShortcut(press("?", { shiftKey: true }, document.createElement("textarea")));
    expect(useUiStore.getState().shortcutsOpen).toBe(false);
  });
  describe("full screen and source preview", () => {
    const sent: string[] = [];
    const editor = () => {
      useProjectStore.setState({
        state: {
          ...state,
          project: { duration: 1000, settings: { frameRate: { num: 25, den: 1 } }, tracks: [], media: [] },
        } as unknown as ProjectState,
      });
      useUiStore.setState({ view: "editor" });
      selectionStore.setState({ clips: ["a"], gap: null });
      mockCommands({
        togglePlayback: () => {
          sent.push("toggle");
          return null;
        },
        setPlaybackTarget: ({ target }) => {
          sent.push(`target ${target.kind}`);
          return 50;
        },
      });
    };

    afterEach(() => {
      sent.length = 0;
      setFullscreen.mockClear();
      usePreviewStore.setState({ fullScreen: false });
      playheadStore.setState({ source: null, seekGeneration: null });
      selectionStore.setState({ clips: [], gap: null });
    });

    it("toggles the before/after compare with backslash (F2.37)", () => {
      editor();
      mockCommands({ setPreviewCompare: () => undefined });
      handleShortcut(press("\\"));
      expect(usePreviewStore.getState().compare).toBe(true);
      handleShortcut(press("\\"));
      expect(usePreviewStore.getState().compare).toBe(false);
    });

    it("enters full screen with F and leaves it with Escape, which deselects only afterwards", () => {
      editor();
      handleShortcut(press("f"));
      expect(usePreviewStore.getState().fullScreen).toBe(true);
      expect(setFullscreen).toHaveBeenLastCalledWith(true);

      handleShortcut(press("Escape"));
      expect(usePreviewStore.getState().fullScreen).toBe(false);
      expect(setFullscreen).toHaveBeenLastCalledWith(false);
      expect(selectionStore.getState().clips).toEqual(["a"]);

      handleShortcut(press("Escape"));
      expect(selectionStore.getState().clips).toEqual([]);
      expect(setFullscreen).toHaveBeenCalledTimes(2);
    });

    it("still plays with Space in full screen", async () => {
      editor();
      handleShortcut(press("f"));
      handleShortcut(press(" "));
      await vi.waitFor(() => expect(sent).toEqual(["toggle"]));
    });

    it("goes back to the timeline with Escape during a source preview, and plays the media with Space", async () => {
      editor();
      playheadStore.setState({ source: { media: "m1", time: 0, at: 0, state: "paused", rate: 0 } });
      handleShortcut(press(" "));
      handleShortcut(press("Escape"));
      expect(playheadStore.getState().source).toBeNull();
      expect(selectionStore.getState().clips).toEqual(["a"]);
      await vi.waitFor(() => expect(sent).toEqual(["toggle", "target timeline"]));
    });
  });
});

describe("isInLocalScope", () => {
  it("detects elements inside a data-shortcut-scope panel", () => {
    const panel = document.createElement("div");
    panel.setAttribute("data-shortcut-scope", "media-bin");
    const item = document.createElement("div");
    panel.append(item);
    expect(isInLocalScope(item)).toBe(true);
    expect(isInLocalScope(document.body)).toBe(false);
    expect(isInLocalScope(null)).toBe(false);
  });
});

describe("isInOverlay", () => {
  it("detects elements inside dialogs and menus", () => {
    const dialog = document.createElement("div");
    dialog.setAttribute("role", "dialog");
    const button = document.createElement("button");
    dialog.append(button);
    expect(isInOverlay(button)).toBe(true);
    expect(isInOverlay(document.createElement("button"))).toBe(false);
    expect(isInOverlay(null)).toBe(false);
  });
});

describe("keyframe shortcuts (F2.57, F2.58)", () => {
  it("toggles keyframes with Alt+K and moves between them with Alt+[ and Alt+]", () => {
    expect(findShortcut(key("k", { altKey: true, code: "KeyK" }))?.id).toBe("toggle-keyframe");
    expect(findShortcut(key("[", { altKey: true, code: "BracketLeft" }))?.id).toBe("previous-keyframe");
    expect(findShortcut(key("]", { altKey: true, code: "BracketRight" }))?.id).toBe("next-keyframe");
    // The transport keeps K; brackets without Alt stay free.
    expect(findShortcut(key("k"))?.id).toBe("shuttle-pause");
    expect(findShortcut(key("[", { code: "BracketLeft" }))).toBeUndefined();
  });

  it("matches the physical key when ⌥ changes the character on macOS", () => {
    setPlatform("mac");
    try {
      expect(findShortcut(key("“", { altKey: true, code: "BracketLeft" }))?.id).toBe("previous-keyframe");
      expect(findShortcut(key("‘", { altKey: true, code: "BracketRight" }))?.id).toBe("next-keyframe");
      expect(findShortcut(key("˚", { altKey: true, code: "KeyK" }))?.id).toBe("toggle-keyframe");
    } finally {
      setPlatform("other");
    }
  });

  it("deletes the selected keyframes instead of their clips", () => {
    const withKeys = { ...actionContext(null), keyframesSelected: true };
    expect(findShortcut(key("Delete"), undefined, withKeys)?.id).toBe("delete-keyframes");
    expect(findShortcut(key("Delete"), undefined, actionContext(null))?.id).toBe("delete");
    expect(findShortcut(key("Delete", { shiftKey: true }), undefined, withKeys)?.id).toBe("ripple-delete");
  });
});

describe("macOS shortcuts", () => {
  afterEach(() => {
    setPlatform("other");
    useProjectStore.setState({ state: null });
  });

  it("uses ⌘ as the modifier and never ⌃", () => {
    setPlatform("mac");
    expect(findShortcut(key("z", { metaKey: true }))?.id).toBe("undo");
    // WebKit reports a lower-case key for ⇧⌘Z; the match is case-insensitive.
    expect(findShortcut(key("z", { metaKey: true, shiftKey: true }))?.id).toBe("redo");
    expect(findShortcut(key("y", { metaKey: true }))?.id).toBe("redo");
    expect(findShortcut(key("s", { metaKey: true }))?.id).toBe("save");
    expect(findShortcut(key("z", { ctrlKey: true }))).toBeUndefined();
    expect(findShortcut(key("z", { ctrlKey: true, metaKey: true }))).toBeUndefined();
    expect(findShortcut(key("f", { ctrlKey: true, metaKey: true }))).toBeUndefined();
    expect(findShortcut(key("f"))?.id).toBe("full-screen");
    // Plain B is the beat marker, never Split (⌘B).
    expect(findShortcut(key("b"))?.id).toBe("add-beat-marker");
  });

  it("opens Preferences with ⌘, (and Ctrl+, on Windows)", () => {
    setPlatform("mac");
    expect(findShortcut(key(",", { metaKey: true }))?.id).toBe("preferences");
    setPlatform("other");
    expect(findShortcut(key(",", { ctrlKey: true }))?.id).toBe("preferences");
  });

  it("leaves ⌘Q, ⌘W, ⌘H and ⌘M to the native menu", () => {
    setPlatform("mac");
    for (const k of ["q", "w", "h", "m"]) {
      expect(findShortcut(key(k, { metaKey: true }))).toBeUndefined();
      expect(findShortcut(key(k, { metaKey: true, altKey: true }))).toBeUndefined();
    }
  });

  it("deletes with ⌫ (Backspace) on macOS only", () => {
    setPlatform("mac");
    expect(findShortcut(key("Backspace"))?.id).toBe("delete");
    expect(findShortcut(key("Backspace", { shiftKey: true }))?.id).toBe("ripple-delete");
    expect(findShortcut(key("Delete"))?.id).toBe("delete");
    setPlatform("other");
    expect(findShortcut(key("Backspace"))).toBeUndefined();
    expect(findShortcut(key("Delete"))?.id).toBe("delete");
  });

  it("consumes ⌘Z on the timeline but leaves it to the native Edit menu in a text field", () => {
    setPlatform("mac");
    const onTimeline = press("z", { metaKey: true });
    handleShortcut(onTimeline);
    // Matched (here disabled: nothing to undo), so the native Undo item must not fire as well.
    expect(onTimeline.defaultPrevented).toBe(true);

    const inField = press("z", { metaKey: true }, document.createElement("textarea"));
    handleShortcut(inField);
    expect(inField.defaultPrevented).toBe(false);
  });
});
