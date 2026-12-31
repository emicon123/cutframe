import { afterEach, describe, expect, it, vi } from "vitest";

import { mockCommands } from "@/bindings";
import { useMcpStore } from "@/features/preferences/mcpStore";
import { t } from "@/i18n";
import { setPlatform } from "@/lib/platform";
import { playheadStore } from "@/stores/playheadStore";
import { type ProjectState, useProjectStore } from "@/stores/projectStore";
import { selectionStore } from "@/stores/selectionStore";
import { useUiStore } from "@/stores/uiStore";

import {
  type Action,
  type ActionContext,
  ACTIONS,
  actionContext,
  actionTooltip,
  bindingLabel,
  clipFlags,
  getAction,
  isEnabled,
  modKeyLabel,
  type Menu,
  menuActions,
  MENUS,
  menuModel,
  SEPARATOR,
  shortcutGroups,
  shortcutLabel,
} from "./actions";
import { NO_AI_FLAGS } from "./aiActions";

const ctx = (overrides: Partial<ActionContext> = {}): ActionContext => ({
  loaded: true,
  canUndo: false,
  canRedo: false,
  undoLabel: null,
  redoLabel: null,
  historyPanelOpen: false,
  mediaBinOpen: true,
  inspectorOpen: true,
  editorOpen: true,
  magnetic: true,
  clipsSelected: false,
  gapSelected: false,
  cutSelected: false,
  linkToggle: null,
  canGroup: false,
  canUngroup: false,
  canCombine: false,
  compoundSelected: false,
  insideCompound: false,
  canDetach: false,
  canSyncAudio: false,
  canReplace: false,
  canReverse: false,
  reversed: false,
  textClip: null,
  canPlay: true,
  playing: false,
  looping: false,
  previewingMedia: false,
  fullScreen: false,
  previewQuality: "full",
  compare: false,
  skimming: false,
  voiceoverOpen: false,
  recording: false,
  hasCaptions: false,
  canMergeCaptions: false,
  canSplitCaption: false,
  canKeyframe: false,
  hasKeyframes: false,
  keyframesSelected: false,
  aiConnector: false,
  ...NO_AI_FLAGS,
  ...overrides,
});

const actionItems = (menu: ReturnType<typeof menuModel>[number] | undefined) =>
  (menu?.items ?? [])
    .flatMap((item) => (item.kind === "submenu" ? item.items : [item]))
    .flatMap((item) => (item.kind === "action" ? [item] : []));

/** The actions of one menu, those of its submenus included. */
const itemsOf = (c: ActionContext, id: Menu["id"]) => actionItems(menuModel(c).find((m) => m.id === id));

describe("recording", () => {
  it("disables every action while a voiceover take runs", () => {
    for (const action of ACTIONS) expect(isEnabled(action, ctx({ recording: true }))).toBe(false);
    expect(isEnabled(getAction("record-voiceover"), ctx())).toBe(true);
  });
});

describe("registry", () => {
  it("registers every action once and shows it in at least one menu", () => {
    const ids = ACTIONS.map((a) => a.id);
    expect(new Set(ids).size).toBe(ids.length);
    const inMenus = new Set(MENUS.flatMap(menuActions));
    for (const id of ids) expect(inMenus.has(id)).toBe(true);
  });

  it("uses each key combination for one action only, except bindings that depend on state", () => {
    const combos = ACTIONS.flatMap((a) => a.shortcuts ?? [])
      .filter((binding) => !binding.when)
      .map(bindingLabel);
    expect(new Set(combos).size).toBe(combos.length);
  });

  it("keeps the macOS labels unique too", () => {
    setPlatform("mac");
    try {
      const combos = ACTIONS.flatMap((a) => a.shortcuts ?? [])
        .filter((binding) => !binding.when)
        .map((binding) => bindingLabel(binding));
      expect(new Set(combos).size).toBe(combos.length);
    } finally {
      setPlatform("other");
    }
  });
});

describe("bindingLabel", () => {
  afterEach(() => setPlatform("other"));

  it("formats modifiers and the key", () => {
    expect(shortcutLabel(getAction("save"))).toBe("Ctrl+S");
    expect(shortcutLabel(getAction("save-as"))).toBe("Ctrl+Shift+S");
    expect(shortcutLabel(getAction("exit"))).toBe("");
    expect(bindingLabel({ key: "?", shift: "any" })).toBe("?");
    expect(bindingLabel({ key: "/", mod: true, shift: "any" })).toBe("Ctrl+/");
  });

  it("uses Apple's glyphs on macOS, modifiers in ⌃⌥⇧⌘ order without a separator", () => {
    setPlatform("mac");
    expect(shortcutLabel(getAction("save"))).toBe("⌘S");
    expect(shortcutLabel(getAction("save-as"))).toBe("⇧⌘S");
    expect(shortcutLabel(getAction("redo"))).toBe("⇧⌘Z");
    expect(shortcutLabel(getAction("preferences"))).toBe("⌘,");
    expect(shortcutLabel(getAction("delete"))).toBe("⌫");
    expect(shortcutLabel(getAction("ripple-delete"))).toBe("⇧⌫");
    expect(shortcutLabel(getAction("frame-forward-10"))).toBe("⇧→");
    expect(shortcutLabel(getAction("zoom-to-fit"))).toBe("⇧Z");
    expect(shortcutLabel(getAction("play-pause"))).toBe(t.keys.space);
    expect(bindingLabel({ key: "/", mod: true, shift: "any" })).toBe("⌘/");
    expect(bindingLabel({ key: "Enter", mod: true })).toBe("⌘↩");
    expect(modKeyLabel()).toBe("⌘");
    expect(actionTooltip(getAction("save"), ctx())).toBe(`${t.file.save} (⌘S)`);
  });

  it("keeps the Windows labels on Windows", () => {
    expect(shortcutLabel(getAction("redo"))).toBe("Ctrl+Shift+Z");
    expect(shortcutLabel(getAction("delete"))).toBe("Del");
    expect(bindingLabel({ key: "Enter", mod: true })).toBe("Ctrl+Enter");
    expect(modKeyLabel()).toBe("Ctrl");
  });

  it("names the navigation keys", () => {
    expect(shortcutLabel(getAction("frame-back"))).toBe("Left");
    expect(shortcutLabel(getAction("frame-forward-10"))).toBe("Shift+Right");
    expect(shortcutLabel(getAction("previous-edit"))).toBe("Up");
    expect(shortcutLabel(getAction("next-edit"))).toBe("Down");
    expect(shortcutLabel(getAction("go-to-start"))).toBe("Home");
    expect(shortcutLabel(getAction("go-to-end"))).toBe("End");
    expect(shortcutLabel(getAction("zoom-in"))).toBe("+");
    expect(shortcutLabel(getAction("zoom-to-fit"))).toBe("Shift+Z");
  });
});

describe("menuModel", () => {
  const menus = menuModel(ctx());

  it("builds the menus in order", () => {
    expect(menus.map((m) => m.id)).toEqual(["file", "edit", "clip", "insert", "ai", "view", "help"]);
  });

  // The Edit menu once had 55 entries in one column.
  it("keeps Edit, Clip, Insert and AI short, with Preferences last in Edit", () => {
    for (const id of ["edit", "clip", "insert", "ai"]) {
      const entries = menus.find((m) => m.id === id)?.items.filter((item) => item.kind !== "separator") ?? [];
      expect(entries.length).toBeGreaterThan(0);
      expect(entries.length).toBeLessThanOrEqual(20);
    }
    expect(menus[1]?.items.at(-1)).toMatchObject({ id: "preferences" });
  });

  it("shows the file actions with their shortcuts and separators", () => {
    const file = menus[0];
    expect(actionItems(file).map((i) => [i.label, i.shortcut])).toEqual([
      [t.file.home, ""],
      [t.file.new, "Ctrl+N"],
      [t.file.open, "Ctrl+O"],
      [t.file.save, "Ctrl+S"],
      [t.file.saveAs, "Ctrl+Shift+S"],
      [t.file.versions, ""],
      [t.file.collect, ""],
      [t.file.importMedia, "Ctrl+I"],
      [t.file.addSticker, ""],
      [t.file.importSubtitles, ""],
      [t.file.export, "Ctrl+E"],
      [t.file.exportSubtitles, ""],
      [t.file.projectSettings, ""],
      [t.file.exit, ""],
    ]);
    expect(file?.items.filter((i) => i.kind === "separator")).toHaveLength(6);
  });

  it("names the undo and redo entries and disables them when there is nothing to do", () => {
    const idle = actionItems(menus[1]);
    expect(idle.find((i) => i.id === "undo")).toMatchObject({ label: t.edit.undo, disabled: true });
    expect(idle.find((i) => i.id === "redo")).toMatchObject({ label: t.edit.redo, disabled: true });

    const busy = actionItems(
      menuModel(ctx({ canUndo: true, undoLabel: "addTrack", canRedo: true, redoLabel: "renameTrack" }))[1],
    );
    expect(busy.find((i) => i.id === "undo")).toMatchObject({
      label: t.edit.undoAction(t.history.labels.addTrack),
      shortcut: "Ctrl+Z",
      disabled: false,
    });
    expect(busy.find((i) => i.id === "redo")).toMatchObject({
      label: t.edit.redoAction(t.history.labels.renameTrack),
      shortcut: "Ctrl+Shift+Z",
      disabled: false,
    });
  });

  it("disables project actions before a project is loaded", () => {
    const file = itemsOf(ctx({ loaded: false }), "file");
    const disabled = file.filter((i) => i.disabled).map((i) => i.id);
    expect(disabled).toEqual([
      "go-home",
      "save",
      "save-as",
      "project-versions",
      "collect-project",
      "import-media",
      "add-sticker",
      "import-subtitles",
      "export",
      "export-subtitles",
      "project-settings",
    ]);
  });

  it("checks the history panel toggle when the panel is open", () => {
    const find = (c: ActionContext) => itemsOf(c, "view").find((i) => i.id === "history-panel");
    expect(find(ctx())?.checked).toBe(false);
    expect(find(ctx({ historyPanelOpen: true }))?.checked).toBe(true);
    expect(actionItems(menus[0])[0]?.checked).toBeUndefined();
  });

  it("generates a menu from any registry", () => {
    const action: Action = {
      id: "save",
      label: "Write",
      shortcuts: [{ key: "w", mod: true }],
      run: vi.fn(),
    };
    const custom: Menu[] = [{ id: "file", label: "F", items: ["save", SEPARATOR] }];
    expect(menuModel(ctx(), custom, [action])).toEqual([
      {
        id: "file",
        label: "F",
        items: [
          {
            kind: "action",
            id: "save",
            label: "Write",
            shortcut: "Ctrl+W",
            disabled: false,
            checked: undefined,
          },
          { kind: "separator" },
        ],
      },
    ]);
  });
});

describe("shortcutGroups", () => {
  it("lists every shortcut once, grouped by the first menu that has it", () => {
    const groups = shortcutGroups();
    expect(groups.map((g) => g.label)).toEqual([
      t.menu.file,
      t.menu.edit,
      t.menu.clip,
      t.menu.insert,
      t.menu.view,
    ]);
    expect(groups[1]?.rows).toEqual([
      { id: "undo", label: t.edit.undo, keys: ["Ctrl+Z"] },
      { id: "redo", label: t.edit.redo, keys: ["Ctrl+Shift+Z", "Ctrl+Y"] },
      { id: "cut", label: t.edit.cut, keys: ["Ctrl+X"] },
      { id: "copy", label: t.edit.copy, keys: ["Ctrl+C"] },
      { id: "paste", label: t.edit.paste, keys: ["Ctrl+V"] },
      { id: "duplicate", label: t.edit.duplicate, keys: ["Ctrl+D"] },
      { id: "delete", label: t.edit.delete, keys: ["Del"] },
      { id: "ripple-delete", label: t.edit.rippleDelete, keys: ["Shift+Del"] },
      { id: "select-all", label: t.edit.selectAll, keys: ["Ctrl+A"] },
      { id: "select-at-playhead", label: t.edit.selectAtPlayhead, keys: ["D"] },
      { id: "select-forward", label: t.edit.selectForward, keys: ["Ctrl+Shift+Right"] },
      { id: "select-backward", label: t.edit.selectBackward, keys: ["Ctrl+Shift+Left"] },
      { id: "deselect", label: t.edit.deselect, keys: [t.keys.escape] },
      { id: "set-in", label: t.edit.setIn, keys: ["I"] },
      { id: "set-out", label: t.edit.setOut, keys: ["O"] },
      { id: "clear-range", label: t.edit.clearRange, keys: ["Shift+I", "Shift+O"] },
      { id: "preferences", label: t.edit.preferences, keys: ["Ctrl+,"] },
    ]);
    expect(groups[2]?.rows).toEqual([
      { id: "split", label: t.edit.split, keys: ["Ctrl+B"] },
      { id: "trim-left", label: t.edit.trimLeft, keys: ["Q"] },
      { id: "trim-right", label: t.edit.trimRight, keys: ["W"] },
      { id: "nudge-clip-left", label: t.edit.nudgeLeft, keys: ["Alt+Left"] },
      { id: "nudge-clip-right", label: t.edit.nudgeRight, keys: ["Alt+Right"] },
      { id: "nudge-clip-up", label: t.edit.nudgeUp, keys: ["Alt+Up"] },
      { id: "nudge-clip-down", label: t.edit.nudgeDown, keys: ["Alt+Down"] },
      { id: "copy-attributes", label: t.edit.copyAttributes, keys: ["Ctrl+Alt+C"] },
      { id: "paste-attributes", label: t.edit.pasteAttributes, keys: ["Ctrl+Alt+V"] },
      { id: "toggle-keyframe", label: t.keyframes.toggle, keys: ["Alt+K"] },
      { id: "previous-keyframe", label: t.keyframes.previous, keys: ["Alt+["] },
      { id: "next-keyframe", label: t.keyframes.next, keys: ["Alt+]"] },
      { id: "delete-keyframes", label: t.keyframes.deleteSelected, keys: ["Del"] },
      { id: "group", label: t.edit.group, keys: ["Ctrl+G"] },
      { id: "ungroup", label: t.edit.ungroup, keys: ["Ctrl+Shift+G"] },
      { id: "combine", label: t.edit.combine, keys: ["Alt+G"] },
      { id: "uncombine", label: t.edit.uncombine, keys: ["Alt+Shift+G"] },
      { id: "edit-text", label: t.edit.editText, keys: [t.keys.enter] },
      { id: "merge-captions", label: t.edit.mergeCaptions, keys: ["Ctrl+M"] },
      { id: "split-caption", label: t.edit.splitCaption, keys: [`Ctrl+Shift+${t.keys.enter}`] },
    ]);
    expect(groups[3]?.rows).toEqual([
      { id: "add-text", label: t.edit.addText, keys: ["T"] },
      { id: "freeze-frame", label: t.edit.freezeFrame, keys: ["Shift+F"] },
      { id: "add-marker", label: t.edit.addMarker, keys: ["M"] },
      { id: "add-beat-marker", label: t.edit.addBeatMarker, keys: ["B"] },
    ]);
    expect(groups[4]?.rows).toEqual([
      { id: "play-pause", label: t.playback.playPause, keys: [t.keys.space] },
      { id: "play-from-start", label: t.playback.playFromStart, keys: [`Shift+${t.keys.space}`] },
      { id: "shuttle-reverse", label: t.playback.shuttleReverse, keys: ["J"] },
      { id: "shuttle-pause", label: t.playback.shuttlePause, keys: ["K"] },
      { id: "shuttle-forward", label: t.playback.shuttleForward, keys: ["L"] },
      { id: "back-to-timeline", label: t.playback.backToTimeline, keys: [t.keys.escape] },
      { id: "full-screen", label: t.view.fullScreen, keys: ["F", t.keys.escape] },
      { id: "preview-zoom-in", label: t.view.previewZoomIn, keys: ["Ctrl++", "Ctrl+="] },
      { id: "preview-zoom-out", label: t.view.previewZoomOut, keys: ["Ctrl+-"] },
      { id: "preview-zoom-fit", label: t.view.previewZoomFit, keys: ["Ctrl+0"] },
      { id: "compare", label: t.view.compare, keys: ["\\"] },
      { id: "zoom-in", label: t.view.zoomIn, keys: ["+", "="] },
      { id: "zoom-out", label: t.view.zoomOut, keys: ["-"] },
      { id: "zoom-to-fit", label: t.view.zoomToFit, keys: ["Shift+Z"] },
      { id: "go-to-start", label: t.view.goToStart, keys: ["Home"] },
      { id: "go-to-end", label: t.view.goToEnd, keys: ["End"] },
      { id: "previous-edit", label: t.view.previousEdit, keys: ["Up"] },
      { id: "next-edit", label: t.view.nextEdit, keys: ["Down"] },
      { id: "frame-back", label: t.view.frameBack, keys: ["Left"] },
      { id: "frame-forward", label: t.view.frameForward, keys: ["Right"] },
      { id: "frame-back-10", label: t.view.frameBack10, keys: ["Shift+Left"] },
      { id: "frame-forward-10", label: t.view.frameForward10, keys: ["Shift+Right"] },
      { id: "keyboard-shortcuts", label: t.view.keyboardShortcuts, keys: ["?", "Ctrl+/"] },
    ]);
    const listed = groups.flatMap((g) => g.rows.map((r) => r.id));
    const withShortcuts = ACTIONS.filter((a) => a.shortcuts?.length).map((a) => a.id);
    expect([...listed].sort()).toEqual([...withShortcuts].sort());
  });
});

describe("actionTooltip", () => {
  it("shows the label and the shortcut", () => {
    expect(actionTooltip(getAction("undo"), ctx({ canUndo: true, undoLabel: "addTrack" }))).toBe(
      `${t.edit.undoAction(t.history.labels.addTrack)} (Ctrl+Z)`,
    );
    expect(actionTooltip(getAction("exit"), ctx())).toBe(t.file.exit);
  });
});

describe("panel and preferences actions", () => {
  it("checks the side panel toggles while the panels are open", () => {
    const view = (c: ActionContext) => itemsOf(c, "view");
    const checked = (c: ActionContext, id: string) => view(c).find((i) => i.id === id)?.checked;
    expect(checked(ctx(), "toggle-media-bin")).toBe(true);
    expect(checked(ctx({ mediaBinOpen: false }), "toggle-media-bin")).toBe(false);
    expect(checked(ctx({ inspectorOpen: false }), "toggle-inspector")).toBe(false);
    expect(view(ctx()).find((i) => i.id === "reset-panel-layout")).toMatchObject({ checked: undefined });
  });

  it("opens Preferences from the Edit menu with Ctrl+,", () => {
    const edit = itemsOf(ctx(), "edit");
    expect(edit.at(-1)).toMatchObject({ id: "preferences", label: t.edit.preferences, shortcut: "Ctrl+," });
  });
});

describe("export action", () => {
  const item = (c: ActionContext) => itemsOf(c, "file").find((i) => i.id === "export");

  it("is File → Export… with Ctrl+E and opens the dialog", async () => {
    const { useExportStore } = await import("@/features/export/exportStore");
    expect(item(ctx())).toMatchObject({ label: t.file.export, shortcut: "Ctrl+E", disabled: false });
    expect(getAction("export").blockDefault).toBe(true);
    getAction("export").run();
    await vi.waitFor(() => expect(useExportStore.getState().dialogOpen).toBe(true));
    useExportStore.setState({ dialogOpen: false });
  });

  it("is disabled on an empty timeline and on the home screen", () => {
    expect(item(ctx({ canPlay: false }))?.disabled).toBe(true);
    expect(item(ctx({ editorOpen: false }))?.disabled).toBe(true);
  });
});

describe("actionContext", () => {
  it("is empty before the first project state", () => {
    expect(
      actionContext(null, {
        historyPanelOpen: true,
        mediaBinOpen: false,
        inspectorOpen: true,
        editorOpen: true,
        skimming: false,
        voiceoverOpen: false,
        recording: false,
      }),
    ).toEqual(
      ctx({ loaded: false, historyPanelOpen: true, mediaBinOpen: false, magnetic: false, canPlay: false }),
    );
  });

  it("can play a timeline with content and mirrors the transport flags", () => {
    const state = { project: { duration: 1, magnetic: true }, history: {} } as unknown as ProjectState;
    const c = actionContext(state, undefined, undefined, undefined, {
      playing: true,
      looping: true,
      previewingMedia: false,
    });
    expect(c).toMatchObject({ canPlay: true, playing: true, looping: true });
    const empty = { project: { duration: 0, magnetic: true }, history: {} } as unknown as ProjectState;
    expect(actionContext(empty).canPlay).toBe(false);
  });
});

describe("transport actions", () => {
  it("labels play/pause by the transport state and checks the loop toggle", () => {
    const item = (c: ActionContext, id: string) => itemsOf(c, "view").find((i) => i.id === id);
    expect(item(ctx(), "play-pause")).toMatchObject({ label: t.playback.play, shortcut: t.keys.space });
    expect(item(ctx({ playing: true }), "play-pause")?.label).toBe(t.playback.pause);
    expect(item(ctx(), "loop")).toMatchObject({ checked: false, shortcut: "" });
    expect(item(ctx({ looping: true }), "loop")?.checked).toBe(true);
  });

  it("cannot start an empty timeline but can always pause", () => {
    const item = (c: ActionContext, id: string) => itemsOf(c, "view").find((i) => i.id === id);
    const empty = ctx({ canPlay: false });
    expect(item(empty, "play-pause")?.disabled).toBe(true);
    expect(item(empty, "shuttle-forward")?.disabled).toBe(true);
    expect(item(empty, "shuttle-pause")?.disabled).toBe(false);
    expect(item({ ...empty, playing: true }, "play-pause")?.disabled).toBe(false);
  });
});

describe("home screen", () => {
  it("File → Home is the first File item, has no shortcut and needs the editor", () => {
    const file = menuModel(ctx())[0];
    expect(file?.items[0]).toMatchObject({ kind: "action", id: "go-home", label: t.file.home, shortcut: "" });
    expect(file?.items[1]).toEqual({ kind: "separator" });
    const onHome = itemsOf(ctx({ editorOpen: false }), "file");
    const disabled = (id: string) => onHome.find((item) => item.id === id)?.disabled;
    expect(disabled("go-home")).toBe(true);
    expect(disabled("save")).toBe(true);
    expect(disabled("import-media")).toBe(true);
    expect(disabled("new-project")).toBe(false);
    expect(disabled("open-project")).toBe(false);
  });
});

describe("timeline edit actions", () => {
  /** The commands of the old, single Edit menu: they are in three menus now. */
  const edit = (c: ActionContext) => [...itemsOf(c, "edit"), ...itemsOf(c, "clip"), ...itemsOf(c, "insert")];
  const item = (c: ActionContext, id: string) => edit(c).find((i) => i.id === id);

  it("lists split, delete, trim and clipboard actions in the Edit menu with their shortcuts", () => {
    const shortcuts = Object.fromEntries(edit(ctx()).map((i) => [i.id, i.shortcut]));
    expect(shortcuts).toMatchObject({
      split: "Ctrl+B",
      delete: "Del",
      "ripple-delete": "Shift+Del",
      "trim-left": "Q",
      "trim-right": "W",
      cut: "Ctrl+X",
      copy: "Ctrl+C",
      paste: "Ctrl+V",
      duplicate: "Ctrl+D",
      magnetic: "",
    });
  });

  it("needs a selection for delete and the clip clipboard actions, not for split, Q, W or paste", () => {
    const none = ctx();
    for (const id of ["delete", "ripple-delete", "cut", "copy", "duplicate"])
      expect(item(none, id)?.disabled).toBe(true);
    for (const id of ["split", "trim-left", "trim-right", "paste", "magnetic"])
      expect(item(none, id)?.disabled).toBe(false);
    const clips = ctx({ clipsSelected: true });
    for (const id of ["delete", "ripple-delete", "cut", "copy", "duplicate"])
      expect(item(clips, id)?.disabled).toBe(false);
    const gap = ctx({ gapSelected: true });
    expect(item(gap, "delete")?.disabled).toBe(false);
    expect(item(gap, "copy")?.disabled).toBe(true);
  });

  it("disables every edit on the home screen", () => {
    const home = ctx({ editorOpen: false, clipsSelected: true });
    for (const id of ["split", "delete", "trim-left", "copy", "paste", "magnetic"])
      expect(item(home, id)?.disabled).toBe(true);
  });

  it("shows the magnetic main track as a toggle", () => {
    expect(item(ctx({ magnetic: true }), "magnetic")?.checked).toBe(true);
    expect(item(ctx({ magnetic: false }), "magnetic")?.checked).toBe(false);
  });

  it("labels the link toggle by what it would do and enables it only when it applies", () => {
    expect(item(ctx(), "link-toggle")).toMatchObject({ label: t.edit.link, disabled: true, shortcut: "" });
    expect(item(ctx({ linkToggle: "link" }), "link-toggle")).toMatchObject({
      label: t.edit.link,
      disabled: false,
    });
    expect(item(ctx({ linkToggle: "unlink" }), "link-toggle")).toMatchObject({
      label: t.edit.unlink,
      disabled: false,
    });
    expect(item(ctx({ linkToggle: "link", editorOpen: false }), "link-toggle")?.disabled).toBe(true);
  });

  it("offers group and ungroup with their shortcuts when they apply", () => {
    expect(item(ctx(), "group")).toMatchObject({
      label: t.edit.group,
      disabled: true,
      shortcut: "Ctrl+G",
    });
    expect(item(ctx({ canGroup: true }), "group")?.disabled).toBe(false);
    expect(item(ctx(), "ungroup")).toMatchObject({
      label: t.edit.ungroup,
      disabled: true,
      shortcut: "Ctrl+Shift+G",
    });
    expect(item(ctx({ canUngroup: true }), "ungroup")?.disabled).toBe(false);
    expect(item(ctx({ canUngroup: true, editorOpen: false }), "ungroup")?.disabled).toBe(true);
  });

  it("enables detach audio only for clips that still make sound", () => {
    expect(item(ctx({ clipsSelected: true }), "detach-audio")?.disabled).toBe(true);
    expect(item(ctx({ clipsSelected: true, canDetach: true }), "detach-audio")?.disabled).toBe(false);
  });

  it("offers replace media for a selected media clip (F1.51, F3.75)", () => {
    expect(item(ctx({ clipsSelected: true }), "replace-media")?.disabled).toBe(true);
    expect(item(ctx({ clipsSelected: true, canReplace: true }), "replace-media")?.disabled).toBe(false);
    expect(item(ctx({ clipsSelected: true, canReplace: true }), "replace-media")?.label).toBe(
      t.timeline.replaceMedia.action,
    );
  });

  it("selects the clip at the playhead with D, walking stacked clips", () => {
    useProjectStore.setState({
      state: {
        project: {
          duration: 100,
          settings: { frameRate: { num: 25, den: 1 } },
          tracks: [
            { id: "v1", kind: "video", locked: false, clips: [{ id: "a", start: 0, duration: 50 }] },
            { id: "v2", kind: "video", locked: false, clips: [{ id: "c", start: 0, duration: 50 }] },
          ],
        },
      } as unknown as ProjectState,
    });
    playheadStore.setState({ time: 10 });
    selectionStore.setState({ clips: [], gap: null });
    const select = getAction("select-at-playhead");
    select.run();
    expect(selectionStore.getState().clips).toEqual(["a"]);
    select.run();
    expect(selectionStore.getState().clips).toEqual(["c"]);
    select.run();
    expect(selectionStore.getState().clips).toEqual(["a"]);
    useProjectStore.setState({ state: null });
    selectionStore.setState({ clips: [], gap: null });
  });

  it("offers freeze frame with Shift+F and reverse as a toggle in the Edit menu (F1.81, F1.82)", () => {
    const freeze = item(ctx(), "freeze-frame");
    expect(freeze).toMatchObject({ label: t.edit.freezeFrame, shortcut: "Shift+F", disabled: false });
    expect(item(ctx({ editorOpen: false }), "freeze-frame")?.disabled).toBe(true);
    expect(item(ctx({ clipsSelected: true }), "reverse")).toMatchObject({ disabled: true, checked: false });
    expect(item(ctx({ clipsSelected: true, canReverse: true, reversed: true }), "reverse")).toMatchObject({
      disabled: false,
      checked: true,
    });
  });

  it("lists the new shortcuts in the reference panel under Edit and Clip", () => {
    const rows = shortcutGroups().find((g) => g.id === "edit")?.rows ?? [];
    expect(rows.find((r) => r.id === "ripple-delete")?.keys).toEqual(["Shift+Del"]);
    const clip = shortcutGroups().find((g) => g.id === "clip")?.rows ?? [];
    expect(clip.find((r) => r.id === "split")?.label).toBe(t.edit.split);
  });
});

describe("clipFlags", () => {
  const state = {
    project: {
      tracks: [
        {
          id: "v",
          kind: "video",
          clips: [
            {
              id: "a",
              duration: 1,
              link: null,
              audio: {},
              source: { kind: "media", media: "m", sourceIn: 0, speed: 100, reverse: false },
            },
            { id: "i", duration: 1, link: null, source: { kind: "media", media: "img", sourceIn: 0 } },
          ],
        },
        {
          id: "s",
          kind: "audio",
          clips: [
            {
              id: "b",
              duration: 1,
              link: null,
              audio: {},
              source: { kind: "media", media: "m", sourceIn: 0, speed: 100, reverse: true },
            },
          ],
        },
      ],
      media: [
        { id: "m", kind: "video" },
        { id: "img", kind: "image" },
      ],
    },
  } as unknown as ProjectState;

  it("offers export from inside an empty compound clip, and compound edits when they apply (F2.90)", () => {
    const enabled = (id: "export" | "combine" | "uncombine" | "open-compound", c: Partial<ActionContext>) =>
      isEnabled(getAction(id), ctx(c));
    expect(enabled("export", { canPlay: false })).toBe(false);
    expect(enabled("export", { canPlay: false, insideCompound: true })).toBe(true);
    expect(enabled("combine", {})).toBe(false);
    expect(enabled("combine", { canCombine: true })).toBe(true);
    for (const id of ["uncombine", "open-compound"] as const) {
      expect(enabled(id, { clipsSelected: true })).toBe(false);
      expect(enabled(id, { compoundSelected: true })).toBe(true);
    }
  });

  it("derives group and ungroup from the selection with its companions", () => {
    expect(clipFlags(state, ["a", "b"])).toMatchObject({ canGroup: true, canUngroup: false });
    expect(clipFlags(state, ["a"])).toMatchObject({ canGroup: false, canUngroup: false });
  });

  it("derives the link toggle and detach from the selected clips", () => {
    expect(clipFlags(state, ["a", "b"])).toMatchObject({ linkToggle: "link", canDetach: true });
    expect(clipFlags(state, ["b"])).toMatchObject({ linkToggle: null, canDetach: false });
    expect(clipFlags(null, ["a"])).toEqual({
      linkToggle: null,
      canGroup: false,
      canUngroup: false,
      canCombine: false,
      compoundSelected: false,
      canDetach: false,
      canSyncAudio: false,
      canReplace: false,
      canReverse: false,
      reversed: false,
      textClip: null,
      canMergeCaptions: false,
      canKeyframe: false,
      hasKeyframes: false,
      ...NO_AI_FLAGS,
    });
  });

  it("offers reverse for video and audio clips, checked when all of them play reversed (F1.81)", () => {
    expect(clipFlags(state, ["a", "b"])).toMatchObject({ canReverse: true, reversed: false });
    expect(clipFlags(state, ["b", "i"])).toMatchObject({ canReverse: true, reversed: true });
    expect(clipFlags(state, ["i"])).toMatchObject({ canReverse: false, reversed: false });
  });

  it("offers replace media for a media clip on a video or audio track (F1.51)", () => {
    expect(clipFlags(state, ["a"])).toMatchObject({ canReplace: true });
    expect(clipFlags(state, ["b"])).toMatchObject({ canReplace: true });
    expect(clipFlags(null, [])).toMatchObject({ canReplace: false });
  });
});

describe("preview actions (F1.55, F1.61-F1.63, F1.17)", () => {
  const view = (c: ActionContext) => itemsOf(c, "view");
  const item = (c: ActionContext, id: string) => view(c).find((i) => i.id === id);

  it("checks the quality in use", () => {
    const half = ctx({ previewQuality: "half" });
    expect(item(half, "preview-quality-half")?.checked).toBe(true);
    expect(item(half, "preview-quality-full")?.checked).toBe(false);
    expect(item(half, "preview-quality-quarter")).toMatchObject({ label: t.view.previewQuality.quarter });
  });

  it("labels full screen by state, with F", () => {
    expect(item(ctx(), "full-screen")).toMatchObject({
      label: t.view.fullScreen,
      shortcut: "F",
      checked: false,
    });
    expect(item(ctx({ fullScreen: true }), "full-screen")).toMatchObject({
      label: t.view.exitFullScreen,
      checked: true,
    });
  });

  it("shows the skimming toggle and the preview zoom shortcuts", () => {
    expect(item(ctx({ skimming: true }), "skimming")?.checked).toBe(true);
    expect(item(ctx(), "skimming")?.checked).toBe(false);
    expect(item(ctx(), "preview-zoom-in")?.shortcut).toBe("Ctrl++");
    expect(item(ctx(), "preview-zoom-fit")?.shortcut).toBe("Ctrl+0");
  });

  it("plays a previewed media item even on an empty timeline and goes back only from one", () => {
    const empty = ctx({ canPlay: false, previewingMedia: true });
    expect(item(empty, "play-pause")?.disabled).toBe(false);
    expect(item(empty, "shuttle-forward")?.disabled).toBe(false);
    expect(item(empty, "back-to-timeline")?.disabled).toBe(false);
    expect(item(ctx(), "back-to-timeline")?.disabled).toBe(true);
  });
});

describe("AI menu", () => {
  const item = (c: ActionContext, id: string) => itemsOf(c, "ai").find((i) => i.id === id);

  it("starts with the connector switch and the way to its settings, also on the home screen", () => {
    const home = ctx({ editorOpen: false });
    expect(itemsOf(home, "ai").slice(0, 2)).toMatchObject([
      { id: "ai-connector", disabled: false, checked: false },
      { id: "connect-claude-desktop", disabled: false },
    ]);
    expect(item(ctx({ aiConnector: true }), "ai-connector")?.checked).toBe(true);
    expect(item(home, "auto-captions")?.disabled).toBe(true);
  });

  it("opens Preferences on the AI connector tab", () => {
    getAction("connect-claude-desktop").run();
    expect(useUiStore.getState()).toMatchObject({ preferencesOpen: true, preferencesTab: "integrations" });
    getAction("preferences").run();
    expect(useUiStore.getState().preferencesTab).toBe("general");
    useUiStore.getState().setPreferencesOpen(false);
  });

  it("turns the connector on and off", async () => {
    const sent: boolean[] = [];
    mockCommands({
      setMcpEnabled: ({ enabled }) => {
        sent.push(enabled);
        return { enabled, listening: enabled, endpoint: null, error: null };
      },
    });
    getAction("ai-connector").run();
    await vi.waitFor(() => expect(useMcpStore.getState().status?.enabled).toBe(true));
    getAction("ai-connector").run();
    await vi.waitFor(() => expect(useMcpStore.getState().status?.enabled).toBe(false));
    expect(sent).toEqual([true, false]);
    useMcpStore.setState({ status: null });
  });

  it("enables the clip functions only for clips they work on", () => {
    const ids = ["read-aloud", "auto-reframe", "remove-background", "retouch", "remove-object", "upscale"];
    for (const id of ids) expect(item(ctx({ clipsSelected: true }), id)?.disabled).toBe(true);
    const c = ctx({ clipsSelected: true, canUpscale: true, canRemoveObject: true });
    expect(item(c, "upscale")?.disabled).toBe(false);
    expect(item(c, "remove-object")?.disabled).toBe(false);
    expect(item(c, "read-aloud")?.disabled).toBe(true);
  });

  it("shows the panels of the functions that need no clip", () => {
    getAction("content-search").run();
    expect(useUiStore.getState()).toMatchObject({ leftTab: "media", mediaSearch: "content" });
    getAction("auto-edit").run();
    expect(useUiStore.getState()).toMatchObject({ leftTab: "auto", autoMode: "edit" });
    getAction("auto-highlights").run();
    expect(useUiStore.getState().autoMode).toBe("highlights");
    useUiStore.setState({ leftTab: "media", mediaSearch: "name" });
  });
});
