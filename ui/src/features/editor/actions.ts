import { useStore } from "zustand";
import { useShallow } from "zustand/react/shallow";

import { type ClipId, commands, type PreviewQuality, type ShapeKind } from "@/bindings";
import { canSyncAudio, syncByAudio } from "@/features/audio-sync/audioSync";
import { showAuto, showHighlights } from "@/features/auto/openAuto";
import {
  exportSubtitles,
  importSubtitles,
  mergeSelectedCaptions,
  splitAtCaret,
} from "@/features/captions/captionActions";
import { captionTracks, mergeForSelection, pickTrack } from "@/features/captions/captions";
import { openTranscriptionDialog, useCaptionStore } from "@/features/captions/captionStore";
import { openExportDialog } from "@/features/export/exportStore";
import {
  deleteSelectedKeyframes,
  jumpToKeyframe,
  selectedKeyframeRefs,
  toggleClipKeyframes,
} from "@/features/keyframes/keyframeActions";
import { hasAnimation } from "@/features/keyframes/keyframes";
import { importFromDialog } from "@/features/media-bin/importActions";
import { openLogsFolder } from "@/features/notifications/logs";
import { setMcpEnabled, useMcpStore } from "@/features/preferences/mcpStore";
import {
  QUALITIES,
  setPreviewQuality,
  setPreviewZoom,
  toggleFullScreen,
  togglePreviewCompare,
  usePreviewStore,
  zoomPreview,
} from "@/features/preview/previewStore";
import { FIT } from "@/features/preview/previewView";
import { playFromStart, shuttle, toggleLoop, togglePlayback } from "@/features/preview/transport";
import { addAdjustmentLayer } from "@/features/looks/lookActions";
import { collectProject } from "@/features/project/archive";
import { fileActions } from "@/features/project/fileActions";
import { checkForUpdates } from "@/features/updater/updater";
import { toggleVoiceover } from "@/features/voiceover/voiceoverStore";
import {
  combineSelection,
  combineState,
  openSelectedCompound,
  selectedCompound,
  uncombineSelection,
} from "@/features/timeline/compounds";
import {
  addBeatMarker,
  addTimelineMarker,
  copyClipAttributes,
  copySelection,
  cutSelection,
  deleteSelection,
  detachSelectedAudio,
  duplicateSelection,
  freezeAtPlayhead,
  groupSelection,
  markRange,
  nudgeSelection,
  pasteAtPlayhead,
  pasteClipAttributes,
  selectBeyondPlayhead,
  splitAtPlayhead,
  toggleLinkSelection,
  toggleMagnetic,
  toggleReverseSelection,
  trimToPlayhead,
  ungroupSelection,
} from "@/features/timeline/editActions";
import {
  canDetachAudio,
  canGroup,
  canReplaceMedia,
  canUngroup,
  findClip,
  linkToggle,
  type LinkToggle,
} from "@/features/timeline/linking";
import { openReplaceMedia } from "@/features/timeline/replaceMediaStore";
import { mediaKinds, reverseState } from "@/features/timeline/retime";
import { addShape } from "@/features/shapes/shapeActions";
import { SHAPE_KINDS } from "@/features/shapes/shapeStyle";
import { addStickerFromDialog } from "@/features/stickers/stickerActions";
import { addTextAtPlayhead, editSelectedText, selectedTextClip } from "@/features/text/addText";
import {
  fitTimeline,
  goToEnd,
  goToStart,
  jumpToEdit,
  selectClipAtPlayhead,
  stepFrames,
  zoomStep,
} from "@/features/timeline/navActions";
import { historyLabelText, t } from "@/i18n";
import { isMac } from "@/lib/platform";
import { run } from "@/stores/appStore";
import { keyframeSelectionStore } from "@/stores/keyframeSelectionStore";
import { playheadStore, previewTimeline } from "@/stores/playheadStore";
import { type ProjectState, useProjectStore } from "@/stores/projectStore";
import { clearSelection, selectAll, selectionStore } from "@/stores/selectionStore";
import { openCompoundsOf } from "@/stores/openTimeline";
import { clearRange } from "@/stores/timelineViewStore";
import { useUiStore } from "@/stores/uiStore";

import {
  type AiFlags,
  aiFlags,
  NO_AI_FLAGS,
  reframeSelection,
  selectedVideo,
  showContentSearch,
  showInspectorSection,
} from "./aiActions";
import { resetPanelLayout, togglePanel } from "./layout";

/**
 * A key combination. `mod` is the platform's shortcut modifier: Ctrl on Windows, âŚ on macOS
 * (`lib/platform.ts`). `alt` must match the binding: absent means Alt must not be held (Alt
 * bypasses snapping while dragging). Ctrl on macOS never matches: those keys are text-editing keys
 * there and âŚâŚF belongs to the native menu (full screen).
 */
export type KeyBinding = {
  /** `KeyboardEvent.key`, compared case-insensitively. */
  key: string;
  /**
   * `KeyboardEvent.code` that also matches (the physical key). For Alt bindings: on macOS ⌥
   * changes the character a key types (⌥[ types “), so `key` alone would never match there.
   */
  code?: string;
  /** Ctrl on Windows, ⌘ on macOS. */
  mod?: boolean;
  /** Alt must be held; absent means Alt must not be held. */
  alt?: boolean;
  /**
   * `"any"` for a symbol whose key needs Shift on some layouts (`?`, `/`), so the binding matches
   * with or without it and the label does not show Shift.
   */
  shift?: boolean | "any";
  /**
   * The binding applies only while this holds, so one key can serve several actions by state
   * (Escape: leave full screen, leave a source preview, else deselect).
   */
  when?: (ctx: ActionContext) => boolean;
};

/** What actions read to decide their menu label, enabled and checked state. */
export type ActionContext = {
  loaded: boolean;
  canUndo: boolean;
  canRedo: boolean;
  /** `HistoryLabel` key of the entry undo would revert. */
  undoLabel: string | null;
  redoLabel: string | null;
  historyPanelOpen: boolean;
  mediaBinOpen: boolean;
  inspectorOpen: boolean;
  /** The editor is shown (not the home screen); file and project actions need it. */
  editorOpen: boolean;
  /** The project's main track is magnetic (`ProjectView.magnetic`). */
  magnetic: boolean;
  /** At least one timeline clip is selected. */
  clipsSelected: boolean;
  /** A gap on the timeline is selected. */
  gapSelected: boolean;
  /** A cut (with or without a transition) on the timeline is selected (task 0550). */
  cutSelected: boolean;
  /** What the link toggle would do with the selected clips (F1.49). */
  linkToggle: LinkToggle;
  /** The selection with its companions is two or more clips, not one whole group already. */
  canGroup: boolean;
  /** A selected clip is in a group. */
  canUngroup: boolean;
  /** The selection has a clip that draws, so it can become a compound clip (F2.90). */
  canCombine: boolean;
  /** Exactly one compound clip is selected: uncombine and open act on it. */
  compoundSelected: boolean;
  /** The inside of a compound clip is open instead of the main timeline. */
  insideCompound: boolean;
  /** A selected clip still plays its own sound, so detach audio applies (F1.50). */
  canDetach: boolean;
  /** The selection has clips that can be synced by their sound (F3.58). */
  canSyncAudio: boolean;
  /** The first selected clip is media on a video or audio track, so replace media applies (F1.51). */
  canReplace: boolean;
  /** A selected clip is a video or audio media clip, so reverse applies (F1.81). */
  canReverse: boolean;
  /** Every selected clip that can be reversed plays reversed (the toggle's check mark). */
  reversed: boolean;
  /** The one selected title, which Enter opens in the docked editor (F2.02). */
  textClip: ClipId | null;
  /** The timeline has content, so it can play (an empty one does not). */
  canPlay: boolean;
  /** The transport plays (any rate), from the latest `playbackTick`. */
  playing: boolean;
  /** Loop playback is on. */
  looping: boolean;
  /** A media item plays in the preview on its own instead of the timeline (F1.17). */
  previewingMedia: boolean;
  /** The preview fills the full-screen window (F1.63). */
  fullScreen: boolean;
  previewQuality: PreviewQuality;
  /** The preview shows the before/after split (F2.37). */
  compare: boolean;
  /** Hover skimming on the timeline is on (F1.55). */
  skimming: boolean;
  /** The Voiceover panel is open (F2.78). */
  voiceoverOpen: boolean;
  /** A voiceover take is counting down or recording: every action is disabled (§6.4). */
  recording: boolean;
  /** The project has a caption track, so subtitles can be exported (F3.06). */
  hasCaptions: boolean;
  /** The selected captions can be merged (F3.02): consecutive ones, or one with the next. */
  canMergeCaptions: boolean;
  /** A caption field's caret can split its caption (F3.02). */
  canSplitCaption: boolean;
  /** A selected clip draws or makes sound, so it can get keyframes (task 0520). */
  canKeyframe: boolean;
  /** A selected clip has keyframes: previous / next keyframe apply (F2.57). */
  hasKeyframes: boolean;
  /** Keyframe diamonds are selected on the timeline: Delete removes them (F2.58). */
  keyframesSelected: boolean;
  /** The local AI connector (MCP) is on. */
  aiConnector: boolean;
} & AiFlags;

/** The selection-store part of the context. */
export type SelectionFlags = Pick<ActionContext, "clipsSelected" | "gapSelected" | "cutSelected">;

/** The part that depends on both the selection and the clips it names. */
export type ClipFlags = Pick<
  ActionContext,
  | "linkToggle"
  | "canGroup"
  | "canUngroup"
  | "canCombine"
  | "compoundSelected"
  | "canDetach"
  | "canSyncAudio"
  | "canReplace"
  | "canReverse"
  | "reversed"
  | "textClip"
  | "canMergeCaptions"
  | "canKeyframe"
  | "hasKeyframes"
  | keyof AiFlags
>;

/** The AI-connector part of the context. */
export type ConnectorFlags = Pick<ActionContext, "aiConnector">;

/** The keyframe-selection part of the context. */
export type KeyframeFlags = Pick<ActionContext, "keyframesSelected">;

/** The captions-store part of the context. */
export type CaptionFlags = Pick<ActionContext, "canSplitCaption">;

/** The playhead-store part of the context. */
export type PlaybackFlags = Pick<ActionContext, "playing" | "looping" | "previewingMedia">;

/** The preview-store part of the context. */
export type PreviewFlags = Pick<ActionContext, "fullScreen" | "previewQuality" | "compare">;

/** The UI-store part of the context. */
export type UiFlags = Pick<
  ActionContext,
  | "historyPanelOpen"
  | "mediaBinOpen"
  | "inspectorOpen"
  | "editorOpen"
  | "skimming"
  | "voiceoverOpen"
  | "recording"
>;

export type ActionId =
  | "go-home"
  | "new-project"
  | "open-project"
  | "save"
  | "save-as"
  | "import-media"
  | "export"
  | "project-settings"
  | "project-versions"
  | "collect-project"
  | "exit"
  | "undo"
  | "redo"
  | "select-all"
  | "select-at-playhead"
  | "deselect"
  | "split"
  | "delete"
  | "delete-keyframes"
  | "ripple-delete"
  | "trim-left"
  | "trim-right"
  | "cut"
  | "copy"
  | "paste"
  | "duplicate"
  | "nudge-clip-left"
  | "nudge-clip-right"
  | "nudge-clip-up"
  | "nudge-clip-down"
  | "add-marker"
  | "add-beat-marker"
  | "record-voiceover"
  | "toggle-keyframe"
  | "previous-keyframe"
  | "next-keyframe"
  | "copy-attributes"
  | "paste-attributes"
  | "set-in"
  | "set-out"
  | "clear-range"
  | "select-forward"
  | "select-backward"
  | "group"
  | "ungroup"
  | "combine"
  | "uncombine"
  | "open-compound"
  | "link-toggle"
  | "detach-audio"
  | "sync-by-audio"
  | "replace-media"
  | "freeze-frame"
  | "reverse"
  | "add-text"
  | "add-adjustment-layer"
  | "add-shape-rectangle"
  | "add-shape-ellipse"
  | "add-shape-arrow"
  | "add-shape-line"
  | "add-sticker"
  | "edit-text"
  | "auto-captions"
  | "merge-captions"
  | "split-caption"
  | "import-subtitles"
  | "export-subtitles"
  | "magnetic"
  | "preferences"
  | "history-panel"
  | "toggle-media-bin"
  | "toggle-inspector"
  | "reset-panel-layout"
  | "keyboard-shortcuts"
  | "check-for-updates"
  | "open-logs-folder"
  | "about"
  | "ai-connector"
  | "connect-claude-desktop"
  | "auto-highlights"
  | "auto-edit"
  | "content-search"
  | "read-aloud"
  | "auto-reframe"
  | "remove-background"
  | "retouch"
  | "remove-object"
  | "upscale"
  | "play-pause"
  | "play-from-start"
  | "shuttle-reverse"
  | "shuttle-pause"
  | "shuttle-forward"
  | "loop"
  | "frame-back"
  | "frame-forward"
  | "frame-back-10"
  | "frame-forward-10"
  | "previous-edit"
  | "next-edit"
  | "go-to-start"
  | "go-to-end"
  | "zoom-in"
  | "zoom-out"
  | "zoom-to-fit"
  | "back-to-timeline"
  | "full-screen"
  | "preview-zoom-in"
  | "preview-zoom-out"
  | "preview-zoom-fit"
  | "preview-quality-full"
  | "preview-quality-half"
  | "preview-quality-quarter"
  | "skimming"
  | "compare";

/**
 * A user command. Register it once in `ACTIONS`; the main menu, the shortcut reference panel,
 * tooltips and the keyboard handler are all generated from that entry.
 */
export type Action = {
  id: ActionId;
  /** Static name, used in the shortcut reference panel. */
  label: string;
  /** Menu and tooltip text when it depends on state, e.g. "Undo Add Track". */
  menuLabel?: (ctx: ActionContext) => string;
  /** The first one is shown in menus and tooltips; the reference panel lists all. */
  shortcuts?: readonly KeyBinding[];
  /**
   * Always block the WebView default of the shortcuts (WebView2: Ctrl+N new window, Ctrl+O/S
   * file dialogs), even where the action itself is ignored (text fields, open dialogs).
   */
  blockDefault?: boolean;
  /** Absent: always enabled. A disabled action is greyed in menus and its shortcut does nothing. */
  enabled?: (ctx: ActionContext) => boolean;
  /**
   * `"timeline"`: the shortcut acts on the timeline, so it is ignored while focus is inside a
   * panel with its own keyboard handling (`data-shortcut-scope`, e.g. the media bin, where Delete
   * removes media and Ctrl+C must not copy timeline clips).
   */
  scope?: "timeline";
  /** Present for toggles: the menu shows a check mark. */
  checked?: (ctx: ActionContext) => boolean;
  run: () => void;
};

/** A project is loaded and shown in the editor (the home screen's untitled project is not). */
const editing = (ctx: ActionContext) => ctx.loaded && ctx.editorOpen;
const clipsSelected = (ctx: ActionContext) => editing(ctx) && ctx.clipsSelected;
const ui = () => useUiStore.getState();
/** Something can play: the timeline has content, or a media item plays on its own. */
const playable = (ctx: ActionContext) => ctx.canPlay || ctx.previewingMedia;

const QUALITY_ACTION_IDS = {
  full: "preview-quality-full",
  half: "preview-quality-half",
  quarter: "preview-quality-quarter",
} as const satisfies Record<PreviewQuality, ActionId>;

/** F2.75: one action per shape kind (the timeline's Shape menu and Edit → Add shape). */
export const SHAPE_ACTION_IDS = {
  rectangle: "add-shape-rectangle",
  ellipse: "add-shape-ellipse",
  arrow: "add-shape-arrow",
  line: "add-shape-line",
} as const satisfies Record<ShapeKind, ActionId>;

/** F1.61: one checked menu entry per quality level. */
const qualityActions: Action[] = QUALITIES.map((quality) => ({
  id: QUALITY_ACTION_IDS[quality],
  label: t.view.previewQuality[quality],
  enabled: editing,
  checked: (ctx) => ctx.previewQuality === quality,
  run: () => setPreviewQuality(quality),
}));

/** The single registry of editor actions. */
export const ACTIONS: readonly Action[] = [
  {
    id: "go-home",
    label: t.file.home,
    enabled: editing,
    run: () => void fileActions.goHome(),
  },
  {
    id: "new-project",
    label: t.file.new,
    shortcuts: [{ key: "n", mod: true }],
    blockDefault: true,
    run: () => void fileActions.newProject(),
  },
  {
    id: "open-project",
    label: t.file.open,
    shortcuts: [{ key: "o", mod: true }],
    blockDefault: true,
    run: () => void fileActions.openProject(),
  },
  {
    id: "save",
    label: t.file.save,
    shortcuts: [{ key: "s", mod: true }],
    blockDefault: true,
    enabled: editing,
    run: () => void fileActions.save(),
  },
  {
    id: "save-as",
    label: t.file.saveAs,
    shortcuts: [{ key: "s", mod: true, shift: true }],
    blockDefault: true,
    enabled: editing,
    run: () => void fileActions.saveAs(),
  },
  {
    id: "import-media",
    label: t.file.importMedia,
    shortcuts: [{ key: "i", mod: true }],
    enabled: editing,
    run: () => void importFromDialog(),
  },
  // F2.73 (design `stickers-shapes.md` §2): an own sticker (GIF, APNG, animated WebP, PNG) at the
  // playhead; it goes through the normal import job.
  {
    id: "add-sticker",
    label: t.file.addSticker,
    enabled: editing,
    run: () => void addStickerFromDialog(),
  },
  // F3.05, F3.06 (design `captions.md` §2). The File menu exports SRT, YouTube's format; the
  // captions panel and the track menu also offer plain text.
  {
    id: "import-subtitles",
    label: t.file.importSubtitles,
    enabled: editing,
    run: () => void importSubtitles(),
  },
  {
    id: "export-subtitles",
    label: t.file.exportSubtitles,
    enabled: (ctx) => editing(ctx) && ctx.hasCaptions,
    run: exportPanelSubtitles,
  },
  {
    id: "export",
    label: t.file.export,
    shortcuts: [{ key: "e", mod: true }],
    blockDefault: true,
    // Something to export. Also while an export runs: a frame can be exported beside it, and the
    // dialog offers only that then (export.md §10.2).
    // An open compound clip can be empty while the project is not.
    enabled: (ctx) => editing(ctx) && (ctx.canPlay || ctx.insideCompound),
    run: () => void openExportDialog(),
  },
  // F3.59, F3.60 (design `versions-archive.md` §2).
  {
    id: "project-versions",
    label: t.file.versions,
    enabled: editing,
    run: () => ui().setVersionsOpen(true),
  },
  {
    id: "collect-project",
    label: t.file.collect,
    enabled: editing,
    run: () => void collectProject(),
  },
  {
    id: "project-settings",
    label: t.file.projectSettings,
    enabled: editing,
    run: () => ui().setProjectSettingsOpen(true),
  },
  {
    id: "exit",
    label: t.file.exit,
    // The same path as the window's close button: the unsaved-changes prompt, then `confirmClose`.
    run: () => void fileActions.requestClose(),
  },
  {
    id: "undo",
    label: t.edit.undo,
    menuLabel: (ctx) => (ctx.undoLabel ? t.edit.undoAction(historyLabelText(ctx.undoLabel)) : t.edit.undo),
    shortcuts: [{ key: "z", mod: true }],
    enabled: (ctx) => ctx.canUndo,
    run: () => void run(commands.undo()),
  },
  {
    id: "redo",
    label: t.edit.redo,
    menuLabel: (ctx) => (ctx.redoLabel ? t.edit.redoAction(historyLabelText(ctx.redoLabel)) : t.edit.redo),
    shortcuts: [
      { key: "z", mod: true, shift: true },
      { key: "y", mod: true },
    ],
    enabled: (ctx) => ctx.canRedo,
    run: () => void run(commands.redo()),
  },
  {
    id: "select-all",
    label: t.edit.selectAll,
    shortcuts: [{ key: "a", mod: true }],
    scope: "timeline",
    enabled: editing,
    run: selectAll,
  },
  // F3.75: reach a clip without a pointer; D again walks down stacked clips.
  {
    id: "select-at-playhead",
    label: t.edit.selectAtPlayhead,
    shortcuts: [{ key: "d" }],
    scope: "timeline",
    enabled: editing,
    run: selectClipAtPlayhead,
  },
  // Before `deselect`: Escape leaves full screen, then a source preview, and only then deselects.
  {
    id: "full-screen",
    label: t.view.fullScreen,
    menuLabel: (ctx) => (ctx.fullScreen ? t.view.exitFullScreen : t.view.fullScreen),
    shortcuts: [{ key: "f" }, { key: "Escape", when: (ctx) => ctx.fullScreen }],
    enabled: (ctx) => editing(ctx) || ctx.fullScreen,
    checked: (ctx) => ctx.fullScreen,
    run: toggleFullScreen,
  },
  {
    id: "back-to-timeline",
    label: t.playback.backToTimeline,
    shortcuts: [{ key: "Escape", when: (ctx) => ctx.previewingMedia }],
    enabled: (ctx) => ctx.previewingMedia,
    run: previewTimeline,
  },
  {
    id: "deselect",
    label: t.edit.deselect,
    shortcuts: [{ key: "Escape" }],
    run: clearSelection,
  },
  {
    id: "split",
    label: t.edit.split,
    // With no selection, every clip under the playhead on an unlocked track splits.
    shortcuts: [{ key: "b", mod: true }],
    scope: "timeline",
    enabled: editing,
    run: () => void splitAtPlayhead(),
  },
  // F2.58: Delete removes the selected keyframe diamonds instead of their clips.
  {
    id: "delete-keyframes",
    label: t.keyframes.deleteSelected,
    shortcuts: [{ key: "Delete", when: (ctx) => ctx.keyframesSelected }],
    scope: "timeline",
    enabled: (ctx) => editing(ctx) && ctx.keyframesSelected,
    run: deleteSelectedKeyframes,
  },
  {
    id: "delete",
    label: t.edit.delete,
    shortcuts: [{ key: "Delete" }],
    scope: "timeline",
    enabled: (ctx) => editing(ctx) && (ctx.clipsSelected || ctx.gapSelected || ctx.cutSelected),
    run: () => void deleteSelection(false),
  },
  {
    id: "ripple-delete",
    label: t.edit.rippleDelete,
    shortcuts: [{ key: "Delete", shift: true }],
    scope: "timeline",
    enabled: (ctx) => editing(ctx) && (ctx.clipsSelected || ctx.gapSelected),
    run: () => void deleteSelection(true),
  },
  {
    id: "trim-left",
    label: t.edit.trimLeft,
    // With no selection, the main-track clip under the playhead.
    shortcuts: [{ key: "q" }],
    scope: "timeline",
    enabled: editing,
    run: () => void trimToPlayhead("left"),
  },
  {
    id: "trim-right",
    label: t.edit.trimRight,
    shortcuts: [{ key: "w" }],
    scope: "timeline",
    enabled: editing,
    run: () => void trimToPlayhead("right"),
  },
  // F3.75: move the selection with the keyboard; Alt keeps the playhead keys on the arrows.
  {
    id: "nudge-clip-left",
    label: t.edit.nudgeLeft,
    shortcuts: [{ key: "ArrowLeft", alt: true }],
    scope: "timeline",
    enabled: clipsSelected,
    run: () => void nudgeSelection(-1, 0),
  },
  {
    id: "nudge-clip-right",
    label: t.edit.nudgeRight,
    shortcuts: [{ key: "ArrowRight", alt: true }],
    scope: "timeline",
    enabled: clipsSelected,
    run: () => void nudgeSelection(1, 0),
  },
  {
    id: "nudge-clip-up",
    label: t.edit.nudgeUp,
    shortcuts: [{ key: "ArrowUp", alt: true }],
    scope: "timeline",
    enabled: clipsSelected,
    run: () => void nudgeSelection(0, -1),
  },
  {
    id: "nudge-clip-down",
    label: t.edit.nudgeDown,
    shortcuts: [{ key: "ArrowDown", alt: true }],
    scope: "timeline",
    enabled: clipsSelected,
    run: () => void nudgeSelection(0, 1),
  },
  {
    id: "cut",
    label: t.edit.cut,
    shortcuts: [{ key: "x", mod: true }],
    scope: "timeline",
    enabled: clipsSelected,
    run: () => void cutSelection(),
  },
  {
    id: "copy",
    label: t.edit.copy,
    shortcuts: [{ key: "c", mod: true }],
    scope: "timeline",
    enabled: clipsSelected,
    run: () => void copySelection(),
  },
  {
    id: "paste",
    label: t.edit.paste,
    // Rust reports an empty clipboard as an error toast.
    shortcuts: [{ key: "v", mod: true }],
    scope: "timeline",
    enabled: editing,
    run: () => void pasteAtPlayhead(),
  },
  {
    id: "duplicate",
    label: t.edit.duplicate,
    shortcuts: [{ key: "d", mod: true }],
    scope: "timeline",
    enabled: clipsSelected,
    run: () => void duplicateSelection(),
  },
  // F2.88: a timeline marker at the playhead; clip markers live in the markers panel (F2.89).
  {
    id: "add-marker",
    label: t.edit.addMarker,
    shortcuts: [{ key: "m" }],
    scope: "timeline",
    enabled: editing,
    run: () => void addTimelineMarker(),
  },
  // F2.85 (design `audio-basics.md` §6.6): a beat marker on the audio clip under the playhead,
  // also while playing; one undo step per tap.
  {
    id: "add-beat-marker",
    label: t.edit.addBeatMarker,
    shortcuts: [{ key: "b" }],
    scope: "timeline",
    enabled: editing,
    run: () => void addBeatMarker(),
  },
  // F2.78: the Voiceover panel in place of the inspector; again closes it.
  {
    id: "record-voiceover",
    label: t.edit.recordVoiceover,
    enabled: editing,
    checked: (ctx) => ctx.voiceoverOpen,
    run: () => toggleVoiceover(),
  },
  // F2.57 (design `effects.md` §2): Alt+K toggles keyframes at the playhead, Alt+[ / Alt+] move
  // the playhead to the selected clip's previous / next keyframe of any property.
  {
    id: "toggle-keyframe",
    label: t.keyframes.toggle,
    shortcuts: [{ key: "k", alt: true, code: "KeyK" }],
    scope: "timeline",
    enabled: (ctx) => clipsSelected(ctx) && ctx.canKeyframe,
    run: () => toggleClipKeyframes(),
  },
  {
    id: "previous-keyframe",
    label: t.keyframes.previous,
    shortcuts: [{ key: "[", alt: true, code: "BracketLeft" }],
    scope: "timeline",
    enabled: (ctx) => clipsSelected(ctx) && ctx.hasKeyframes,
    run: () => jumpToKeyframe(-1),
  },
  {
    id: "next-keyframe",
    label: t.keyframes.next,
    shortcuts: [{ key: "]", alt: true, code: "BracketRight" }],
    scope: "timeline",
    enabled: (ctx) => clipsSelected(ctx) && ctx.hasKeyframes,
    run: () => jumpToKeyframe(1),
  },
  // F2.96: attributes go through the session clipboard in Rust; the first selected clip is the source.
  {
    id: "copy-attributes",
    label: t.edit.copyAttributes,
    shortcuts: [{ key: "c", mod: true, alt: true }],
    scope: "timeline",
    enabled: clipsSelected,
    run: () => {
      const clip = selectionStore.getState().clips[0];
      if (clip) void copyClipAttributes(clip);
    },
  },
  {
    id: "paste-attributes",
    label: t.edit.pasteAttributes,
    shortcuts: [{ key: "v", mod: true, alt: true }],
    scope: "timeline",
    enabled: clipsSelected,
    run: () => void pasteClipAttributes(selectionStore.getState().clips),
  },
  // F2.97: in/out marks are view state; Shift+I or Shift+O clears both.
  {
    id: "set-in",
    label: t.edit.setIn,
    shortcuts: [{ key: "i" }],
    scope: "timeline",
    enabled: editing,
    run: () => markRange("in"),
  },
  {
    id: "set-out",
    label: t.edit.setOut,
    shortcuts: [{ key: "o" }],
    scope: "timeline",
    enabled: editing,
    run: () => markRange("out"),
  },
  {
    id: "clear-range",
    label: t.edit.clearRange,
    shortcuts: [
      { key: "i", shift: true },
      { key: "o", shift: true },
    ],
    scope: "timeline",
    enabled: editing,
    run: clearRange,
  },
  // F2.98: the playhead divides the timeline; the added clips bring their linked and grouped clips.
  {
    id: "select-forward",
    label: t.edit.selectForward,
    shortcuts: [{ key: "ArrowRight", mod: true, shift: true }],
    scope: "timeline",
    enabled: editing,
    run: () => selectBeyondPlayhead(1),
  },
  {
    id: "select-backward",
    label: t.edit.selectBackward,
    shortcuts: [{ key: "ArrowLeft", mod: true, shift: true }],
    scope: "timeline",
    enabled: editing,
    run: () => selectBeyondPlayhead(-1),
  },
  // WebView2 opens its find bar on Ctrl+G, so the default is always blocked.
  {
    id: "group",
    label: t.edit.group,
    shortcuts: [{ key: "g", mod: true }],
    blockDefault: true,
    scope: "timeline",
    enabled: (ctx) => editing(ctx) && ctx.canGroup,
    run: () => void groupSelection(),
  },
  {
    id: "ungroup",
    label: t.edit.ungroup,
    shortcuts: [{ key: "g", mod: true, shift: true }],
    blockDefault: true,
    scope: "timeline",
    enabled: (ctx) => editing(ctx) && ctx.canUngroup,
    run: () => void ungroupSelection(),
  },
  // F2.90 (design `compound-group-speed-curves.md` §4). A double-click on a compound opens it too.
  {
    id: "combine",
    label: t.edit.combine,
    shortcuts: [{ key: "g", alt: true, code: "KeyG" }],
    scope: "timeline",
    enabled: (ctx) => editing(ctx) && ctx.canCombine,
    run: () => void combineSelection(),
  },
  {
    id: "uncombine",
    label: t.edit.uncombine,
    shortcuts: [{ key: "g", alt: true, shift: true, code: "KeyG" }],
    scope: "timeline",
    enabled: (ctx) => editing(ctx) && ctx.compoundSelected,
    run: () => void uncombineSelection(),
  },
  {
    id: "open-compound",
    label: t.edit.openCompound,
    scope: "timeline",
    enabled: (ctx) => editing(ctx) && ctx.compoundSelected,
    run: () => void openSelectedCompound(),
  },
  {
    id: "link-toggle",
    label: t.edit.linkToggle,
    // No shortcut: the design gives none (timeline design §2).
    menuLabel: (ctx) => (ctx.linkToggle === "unlink" ? t.edit.unlink : t.edit.link),
    scope: "timeline",
    enabled: (ctx) => editing(ctx) && ctx.linkToggle !== null,
    run: () => void toggleLinkSelection(),
  },
  {
    id: "detach-audio",
    label: t.edit.detachAudio,
    scope: "timeline",
    enabled: (ctx) => editing(ctx) && ctx.canDetach,
    run: () => void detachSelectedAudio(),
  },
  {
    // F3.58 (design `audio-sync.md` §2).
    id: "sync-by-audio",
    label: t.edit.syncByAudio,
    scope: "timeline",
    enabled: (ctx) => editing(ctx) && ctx.canSyncAudio,
    run: () => void syncByAudio(selectionStore.getState().clips),
  },
  // F1.51/F3.75: the context menu's replace action, also reachable from the Edit menu.
  {
    id: "replace-media",
    label: t.timeline.replaceMedia.action,
    scope: "timeline",
    enabled: (ctx) => clipsSelected(ctx) && ctx.canReplace,
    run: () => {
      const clip = selectionStore.getState().clips[0];
      if (clip) openReplaceMedia(clip);
    },
  },
  {
    id: "freeze-frame",
    label: t.edit.freezeFrame,
    // The selected video clip under the playhead, else the main-track clip there.
    shortcuts: [{ key: "f", shift: true }],
    scope: "timeline",
    enabled: editing,
    run: () => void freezeAtPlayhead(),
  },
  {
    id: "reverse",
    label: t.edit.reverse,
    // No shortcut: the design gives none (clip-speed-audio design §2).
    scope: "timeline",
    enabled: (ctx) => editing(ctx) && ctx.canReverse,
    checked: (ctx) => ctx.reversed,
    run: () => void toggleReverseSelection(),
  },
  // F2.01, F2.02 (design `text.md` §2).
  {
    id: "add-text",
    label: t.edit.addText,
    shortcuts: [{ key: "t" }],
    scope: "timeline",
    enabled: editing,
    run: () => void addTextAtPlayhead(),
  },
  // F2.34 (design `effects.md` task 0540 §J): a neutral adjustment clip at the playhead.
  {
    id: "add-adjustment-layer",
    label: t.edit.addAdjustmentLayer,
    scope: "timeline",
    enabled: editing,
    run: () => void addAdjustmentLayer(),
  },
  // F2.75 (design `stickers-shapes.md` §2): a default shape at the playhead, selected.
  ...SHAPE_KINDS.map((kind): Action => ({
    id: SHAPE_ACTION_IDS[kind],
    label: t.edit.addShapes[kind],
    scope: "timeline",
    enabled: editing,
    run: () => void addShape(kind),
  })),
  {
    id: "edit-text",
    label: t.edit.editText,
    shortcuts: [{ key: "Enter" }],
    scope: "timeline",
    enabled: (ctx) => editing(ctx) && ctx.textClip !== null,
    run: editSelectedText,
  },
  // F3.01, F3.02 (design `captions.md` §2). Ctrl+M also works in the captions panel, where the
  // rows handle it; Ctrl+Shift+Enter splits in a caption field (the field handles it).
  {
    id: "auto-captions",
    label: t.edit.autoCaptions,
    enabled: editing,
    run: () => openTranscriptionDialog(),
  },
  {
    id: "merge-captions",
    label: t.edit.mergeCaptions,
    // ⌘M stays the native Minimize on macOS.
    shortcuts: [{ key: "m", mod: true, when: () => !isMac() }],
    enabled: (ctx) => editing(ctx) && ctx.canMergeCaptions,
    run: mergeSelectedCaptions,
  },
  {
    id: "split-caption",
    label: t.edit.splitCaption,
    shortcuts: [{ key: "Enter", mod: true, shift: true }],
    enabled: (ctx) => editing(ctx) && ctx.canSplitCaption,
    run: splitAtCaret,
  },
  {
    id: "magnetic",
    label: t.edit.magnetic,
    enabled: editing,
    checked: (ctx) => ctx.magnetic,
    run: () => void toggleMagnetic(),
  },
  {
    id: "preferences",
    label: t.edit.preferences,
    shortcuts: [{ key: ",", mod: true }],
    run: () => ui().setPreferencesOpen(true),
  },
  {
    id: "history-panel",
    label: t.view.historyPanel,
    checked: (ctx) => ctx.historyPanelOpen,
    run: () => ui().setHistoryPanelOpen(!ui().historyPanelOpen),
  },
  {
    id: "toggle-media-bin",
    label: t.view.mediaBin,
    checked: (ctx) => ctx.mediaBinOpen,
    run: () => togglePanel("mediaBin"),
  },
  {
    id: "toggle-inspector",
    label: t.view.inspector,
    checked: (ctx) => ctx.inspectorOpen,
    run: () => togglePanel("inspector"),
  },
  {
    id: "reset-panel-layout",
    label: t.view.resetPanelLayout,
    run: resetPanelLayout,
  },
  {
    id: "keyboard-shortcuts",
    label: t.view.keyboardShortcuts,
    shortcuts: [
      { key: "?", shift: "any" },
      { key: "/", mod: true, shift: "any" },
    ],
    run: () => ui().setShortcutsOpen(true),
  },
  {
    id: "check-for-updates",
    label: t.help.checkForUpdates,
    run: () => void checkForUpdates({ manual: true }),
  },
  {
    id: "open-logs-folder",
    label: t.help.openLogs,
    run: () => void openLogsFolder(),
  },
  {
    id: "about",
    label: t.help.about,
    run: () => ui().setAboutOpen(true),
  },
  // The AI menu (design `mcp-server.md` §3): the connector first, then the functions that run on
  // this computer, which otherwise live in the clip menu, the media menu and the panels.
  {
    id: "ai-connector",
    label: t.ai.connector,
    checked: (ctx) => ctx.aiConnector,
    run: () => void run(setMcpEnabled(!connectorFlags(useMcpStore.getState()).aiConnector)),
  },
  {
    id: "connect-claude-desktop",
    label: t.ai.connectClaude,
    run: () => ui().showPreferencesTab("integrations"),
  },
  {
    id: "auto-highlights",
    label: t.auto.menu.highlights,
    enabled: editing,
    run: () => {
      const clip = selectedVideo();
      if (clip) showHighlights(clip);
      else showAuto("highlights");
    },
  },
  {
    id: "auto-edit",
    label: t.auto.menu.edit,
    enabled: editing,
    run: () => showAuto("edit"),
  },
  {
    id: "content-search",
    label: t.ai.contentSearch,
    enabled: editing,
    run: showContentSearch,
  },
  {
    id: "read-aloud",
    label: t.edit.readAloud,
    enabled: (ctx) => clipsSelected(ctx) && ctx.canReadAloud,
    run: () => showInspectorSection("readAloud"),
  },
  {
    id: "auto-reframe",
    label: t.edit.autoReframe,
    enabled: (ctx) => clipsSelected(ctx) && ctx.canReframe,
    run: reframeSelection,
  },
  {
    id: "remove-background",
    label: t.ai.removeBackground,
    enabled: (ctx) => clipsSelected(ctx) && ctx.canRemoveBackground,
    run: () => showInspectorSection("cutout"),
  },
  {
    id: "retouch",
    label: t.ai.retouch,
    enabled: (ctx) => clipsSelected(ctx) && ctx.canRetouch,
    run: () => showInspectorSection("retouch"),
  },
  {
    id: "remove-object",
    label: t.edit.removeObject,
    enabled: (ctx) => clipsSelected(ctx) && ctx.canRemoveObject,
    run: () => showInspectorSection("removal"),
  },
  {
    id: "upscale",
    label: t.edit.upscale,
    enabled: (ctx) => clipsSelected(ctx) && ctx.canUpscale,
    run: () => showInspectorSection("upscale"),
  },
  // F1.58, F1.59, F1.67, F1.68 (playback design §2). Not timeline-scoped: the transport answers
  // wherever the focus is, except while typing or in a dialog.
  {
    id: "play-pause",
    label: t.playback.playPause,
    menuLabel: (ctx) => (ctx.playing ? t.playback.pause : t.playback.play),
    shortcuts: [{ key: " " }],
    enabled: (ctx) => editing(ctx) && (playable(ctx) || ctx.playing),
    run: togglePlayback,
  },
  {
    id: "play-from-start",
    label: t.playback.playFromStart,
    shortcuts: [{ key: " ", shift: true }],
    enabled: (ctx) => editing(ctx) && playable(ctx),
    run: playFromStart,
  },
  {
    id: "shuttle-reverse",
    label: t.playback.shuttleReverse,
    shortcuts: [{ key: "j" }],
    enabled: (ctx) => editing(ctx) && playable(ctx),
    run: () => shuttle("reverse"),
  },
  {
    id: "shuttle-pause",
    label: t.playback.shuttlePause,
    shortcuts: [{ key: "k" }],
    enabled: editing,
    run: () => shuttle("pause"),
  },
  {
    id: "shuttle-forward",
    label: t.playback.shuttleForward,
    shortcuts: [{ key: "l" }],
    enabled: (ctx) => editing(ctx) && playable(ctx),
    run: () => shuttle("forward"),
  },
  {
    id: "loop",
    label: t.playback.loop,
    // A button and a menu toggle; no default shortcut (playback design §8).
    enabled: editing,
    checked: (ctx) => ctx.looping,
    run: toggleLoop,
  },
  // F1.54, playback design §2. Timeline-scoped, so the arrows keep moving the focus in the media
  // bin's grid and list; a focused slider or menu handles them first (`defaultPrevented`).
  {
    id: "frame-back",
    label: t.view.frameBack,
    shortcuts: [{ key: "ArrowLeft" }],
    scope: "timeline",
    enabled: editing,
    run: () => stepFrames(-1),
  },
  {
    id: "frame-forward",
    label: t.view.frameForward,
    shortcuts: [{ key: "ArrowRight" }],
    scope: "timeline",
    enabled: editing,
    run: () => stepFrames(1),
  },
  {
    id: "frame-back-10",
    label: t.view.frameBack10,
    shortcuts: [{ key: "ArrowLeft", shift: true }],
    scope: "timeline",
    enabled: editing,
    run: () => stepFrames(-10),
  },
  {
    id: "frame-forward-10",
    label: t.view.frameForward10,
    shortcuts: [{ key: "ArrowRight", shift: true }],
    scope: "timeline",
    enabled: editing,
    run: () => stepFrames(10),
  },
  {
    id: "previous-edit",
    label: t.view.previousEdit,
    shortcuts: [{ key: "ArrowUp" }],
    scope: "timeline",
    enabled: editing,
    run: () => jumpToEdit(-1),
  },
  {
    id: "next-edit",
    label: t.view.nextEdit,
    shortcuts: [{ key: "ArrowDown" }],
    scope: "timeline",
    enabled: editing,
    run: () => jumpToEdit(1),
  },
  {
    id: "go-to-start",
    label: t.view.goToStart,
    shortcuts: [{ key: "Home" }],
    scope: "timeline",
    enabled: editing,
    run: goToStart,
  },
  {
    id: "go-to-end",
    label: t.view.goToEnd,
    shortcuts: [{ key: "End" }],
    scope: "timeline",
    enabled: editing,
    run: goToEnd,
  },
  // F1.32. `+` needs Shift on some layouts and `=` is the same key unshifted.
  {
    id: "zoom-in",
    label: t.view.zoomIn,
    shortcuts: [
      { key: "+", shift: "any" },
      { key: "=", shift: "any" },
    ],
    scope: "timeline",
    enabled: editing,
    run: () => zoomStep(1),
  },
  {
    id: "zoom-out",
    label: t.view.zoomOut,
    shortcuts: [{ key: "-" }],
    scope: "timeline",
    enabled: editing,
    run: () => zoomStep(-1),
  },
  {
    id: "zoom-to-fit",
    label: t.view.zoomToFit,
    shortcuts: [{ key: "z", shift: true }],
    scope: "timeline",
    enabled: editing,
    run: fitTimeline,
  },
  // F1.62: Ctrl with the timeline zoom keys; not timeline-scoped, the preview has no focus.
  {
    id: "preview-zoom-in",
    label: t.view.previewZoomIn,
    shortcuts: [
      { key: "+", mod: true, shift: "any" },
      { key: "=", mod: true, shift: "any" },
    ],
    blockDefault: true,
    enabled: editing,
    run: () => zoomPreview(1),
  },
  {
    id: "preview-zoom-out",
    label: t.view.previewZoomOut,
    shortcuts: [{ key: "-", mod: true }],
    blockDefault: true,
    enabled: editing,
    run: () => zoomPreview(-1),
  },
  {
    id: "preview-zoom-fit",
    label: t.view.previewZoomFit,
    shortcuts: [{ key: "0", mod: true }],
    blockDefault: true,
    enabled: editing,
    run: () => setPreviewZoom(FIT),
  },
  ...qualityActions,
  {
    id: "skimming",
    label: t.view.skimming,
    // A toolbar toggle and a menu entry; no default shortcut.
    enabled: editing,
    checked: (ctx) => ctx.skimming,
    run: () => ui().setSkimming(!ui().skimming),
  },
  // F2.37 (design `effects.md` task 0540 §G): before/after split of the preview.
  {
    id: "compare",
    label: t.view.compare,
    shortcuts: [{ key: "\\" }],
    enabled: editing,
    checked: (ctx) => ctx.compare,
    run: togglePreviewCompare,
  },
];

export const SEPARATOR = "-";

type MenuEntry = ActionId | typeof SEPARATOR;

/** Actions that belong together behind one entry, so that a menu stays short. */
export type Submenu = {
  id: "nudge" | "keyframes" | "compound" | "shapes";
  label: string;
  items: readonly MenuEntry[];
};

export type Menu = {
  id: "file" | "edit" | "clip" | "insert" | "ai" | "view" | "help";
  label: string;
  items: readonly (MenuEntry | Submenu)[];
};

/** Every action of a menu, those of its submenus included, in menu order. */
export const menuActions = (menu: Menu): ActionId[] =>
  menu.items
    .flatMap((item) => (typeof item === "string" ? [item] : item.items))
    .filter((item) => item !== SEPARATOR);

/** Main menu layout. An action may appear in several menus; it is still registered once. */
export const MENUS: readonly Menu[] = [
  {
    id: "file",
    label: t.menu.file,
    items: [
      "go-home",
      SEPARATOR,
      "new-project",
      "open-project",
      SEPARATOR,
      "save",
      "save-as",
      "project-versions",
      "collect-project",
      SEPARATOR,
      "import-media",
      "add-sticker",
      "import-subtitles",
      SEPARATOR,
      "export",
      "export-subtitles",
      SEPARATOR,
      "project-settings",
      SEPARATOR,
      "exit",
    ],
  },
  {
    id: "edit",
    label: t.menu.edit,
    items: [
      "undo",
      "redo",
      SEPARATOR,
      "cut",
      "copy",
      "paste",
      "duplicate",
      "delete",
      "ripple-delete",
      SEPARATOR,
      "select-all",
      "select-at-playhead",
      "select-forward",
      "select-backward",
      "deselect",
      SEPARATOR,
      "set-in",
      "set-out",
      "clear-range",
      SEPARATOR,
      "magnetic",
      SEPARATOR,
      "preferences",
    ],
  },
  {
    id: "clip",
    label: t.menu.clip,
    items: [
      "split",
      "trim-left",
      "trim-right",
      {
        id: "nudge",
        label: t.menu.nudge,
        items: ["nudge-clip-left", "nudge-clip-right", "nudge-clip-up", "nudge-clip-down"],
      },
      SEPARATOR,
      "copy-attributes",
      "paste-attributes",
      {
        id: "keyframes",
        label: t.menu.keyframes,
        items: ["toggle-keyframe", "previous-keyframe", "next-keyframe", "delete-keyframes"],
      },
      SEPARATOR,
      "group",
      "ungroup",
      "link-toggle",
      { id: "compound", label: t.menu.compound, items: ["combine", "uncombine", "open-compound"] },
      SEPARATOR,
      "reverse",
      "replace-media",
      "detach-audio",
      "sync-by-audio",
      SEPARATOR,
      "edit-text",
      "merge-captions",
      "split-caption",
    ],
  },
  {
    id: "insert",
    label: t.menu.insert,
    items: [
      "add-text",
      {
        id: "shapes",
        label: t.menu.shapes,
        items: ["add-shape-rectangle", "add-shape-ellipse", "add-shape-arrow", "add-shape-line"],
      },
      "add-sticker",
      "add-adjustment-layer",
      "freeze-frame",
      SEPARATOR,
      "record-voiceover",
      SEPARATOR,
      "add-marker",
      "add-beat-marker",
    ],
  },
  {
    id: "ai",
    label: t.menu.ai,
    items: [
      "ai-connector",
      "connect-claude-desktop",
      SEPARATOR,
      "auto-captions",
      "read-aloud",
      SEPARATOR,
      "auto-highlights",
      "auto-edit",
      "content-search",
      SEPARATOR,
      "auto-reframe",
      "remove-background",
      "retouch",
      "remove-object",
      "upscale",
    ],
  },
  {
    id: "view",
    label: t.menu.view,
    items: [
      "toggle-media-bin",
      "toggle-inspector",
      "history-panel",
      SEPARATOR,
      "play-pause",
      "play-from-start",
      "shuttle-reverse",
      "shuttle-pause",
      "shuttle-forward",
      "loop",
      "back-to-timeline",
      SEPARATOR,
      "full-screen",
      "preview-zoom-in",
      "preview-zoom-out",
      "preview-zoom-fit",
      SEPARATOR,
      "preview-quality-full",
      "preview-quality-half",
      "preview-quality-quarter",
      "compare",
      SEPARATOR,
      "skimming",
      "zoom-in",
      "zoom-out",
      "zoom-to-fit",
      SEPARATOR,
      "go-to-start",
      "go-to-end",
      "previous-edit",
      "next-edit",
      "frame-back",
      "frame-forward",
      "frame-back-10",
      "frame-forward-10",
      SEPARATOR,
      "reset-panel-layout",
      SEPARATOR,
      "keyboard-shortcuts",
    ],
  },
  {
    id: "help",
    label: t.menu.help,
    items: ["keyboard-shortcuts", SEPARATOR, "check-for-updates", "open-logs-folder", SEPARATOR, "about"],
  },
];

const NO_UI_FLAGS: UiFlags = {
  historyPanelOpen: false,
  mediaBinOpen: false,
  inspectorOpen: false,
  editorOpen: false,
  skimming: false,
  voiceoverOpen: false,
  recording: false,
};

const NO_SELECTION: SelectionFlags = { clipsSelected: false, gapSelected: false, cutSelected: false };

const NO_CLIP_FLAGS: ClipFlags = {
  linkToggle: null,
  canDetach: false,
  canSyncAudio: false,
  canReplace: false,
  canReverse: false,
  reversed: false,
  textClip: null,
  canGroup: false,
  canUngroup: false,
  canCombine: false,
  compoundSelected: false,
  canMergeCaptions: false,
  canKeyframe: false,
  hasKeyframes: false,
  ...NO_AI_FLAGS,
};

const NO_CONNECTOR: ConnectorFlags = { aiConnector: false };

const NO_KEYFRAMES: KeyframeFlags = { keyframesSelected: false };

const NO_CAPTIONS: CaptionFlags = { canSplitCaption: false };

const NO_PLAYBACK: PlaybackFlags = { playing: false, looping: false, previewingMedia: false };

const NO_PREVIEW: PreviewFlags = { fullScreen: false, previewQuality: "full", compare: false };

export function actionContext(
  state: ProjectState | null,
  flags: UiFlags = NO_UI_FLAGS,
  selection: SelectionFlags = NO_SELECTION,
  clips: ClipFlags = NO_CLIP_FLAGS,
  playback: PlaybackFlags = NO_PLAYBACK,
  preview: PreviewFlags = NO_PREVIEW,
  captions: CaptionFlags = NO_CAPTIONS,
  keyframes: KeyframeFlags = NO_KEYFRAMES,
  connector: ConnectorFlags = NO_CONNECTOR,
): ActionContext {
  const history = state?.history;
  return {
    loaded: state !== null,
    canUndo: history?.canUndo ?? false,
    canRedo: history?.canRedo ?? false,
    undoLabel: history?.undoLabel ?? null,
    redoLabel: history?.redoLabel ?? null,
    magnetic: state?.project.magnetic ?? false,
    canPlay: (state?.project.duration ?? 0) > 0,
    insideCompound: openCompoundsOf(state).length > 0,
    hasCaptions: captionTracks(state?.project.tracks ?? []).length > 0,
    ...flags,
    ...selection,
    ...clips,
    ...playback,
    ...preview,
    ...captions,
    ...keyframes,
    ...connector,
  };
}

type UiStoreState = ReturnType<typeof useUiStore.getState>;

function uiFlags(s: UiStoreState): UiFlags {
  return {
    historyPanelOpen: s.historyPanelOpen,
    mediaBinOpen: !s.collapsedPanels.mediaBin,
    inspectorOpen: !s.collapsedPanels.inspector,
    editorOpen: s.view === "editor",
    skimming: s.skimming,
    voiceoverOpen: s.voiceoverOpen,
    recording: s.recording,
  };
}

function playbackFlags(s: ReturnType<typeof playheadStore.getState>): PlaybackFlags {
  // The Play button and Space follow whatever plays: the timeline or a media item on its own.
  const state = s.source?.state ?? s.state;
  return { playing: state === "playing", looping: s.looping, previewingMedia: s.source !== null };
}

type PreviewStoreState = ReturnType<typeof usePreviewStore.getState>;

function previewFlags(s: PreviewStoreState): PreviewFlags {
  return { fullScreen: s.fullScreen, previewQuality: s.quality, compare: s.compare };
}

type SelectionStoreState = ReturnType<typeof selectionStore.getState>;

function selectionFlags(s: SelectionStoreState): SelectionFlags {
  return { clipsSelected: s.clips.length > 0, gapSelected: s.gap !== null, cutSelected: s.cut !== null };
}

export function clipFlags(state: ProjectState | null, selected: readonly ClipId[]): ClipFlags {
  const tracks = state?.project.tracks ?? [];
  const reverse =
    state && selected.length > 0 ? reverseState(tracks, mediaKinds(state.project.media), selected) : null;
  const first = selected[0] === undefined ? null : findClip(tracks, selected[0]);
  const chosen = new Set(selected);
  const animatable = tracks.flatMap((track) =>
    track.clips.filter((clip) => chosen.has(clip.id) && (clip.visual != null || clip.audio != null)),
  );
  return {
    linkToggle: linkToggle(tracks, selected),
    canGroup: canGroup(tracks, selected),
    canUngroup: canUngroup(tracks, selected),
    canCombine: combineState(tracks, state?.project.mainTrack, selected) !== null,
    compoundSelected: selectedCompound(tracks, selected) !== null,
    canDetach: canDetachAudio(tracks, selected),
    canSyncAudio: state !== null && canSyncAudio(state.project, selected),
    canReplace: first !== null && canReplaceMedia(first.track.kind, first.clip),
    canReverse: reverse !== null,
    reversed: reverse?.reversed ?? false,
    textClip: selectedTextClip(tracks, selected),
    canMergeCaptions: mergeForSelection(tracks, selected) !== null,
    canKeyframe: animatable.length > 0,
    hasKeyframes: animatable.some(hasAnimation),
    ...aiFlags(state, selected),
  };
}

let latestClipFlags: { state: ProjectState | null; selected: readonly ClipId[]; flags: ClipFlags } | null =
  null;

/**
 * `clipFlags`, worked out once per project state and selection: it goes over every clip, and every
 * mounted button and menu asks for it on every edit and drag step.
 */
function sharedClipFlags(state: ProjectState | null, selected: readonly ClipId[]): ClipFlags {
  if (latestClipFlags?.state !== state || latestClipFlags.selected !== selected)
    latestClipFlags = { state, selected, flags: clipFlags(state, selected) };
  return latestClipFlags.flags;
}

/** Whether the selected diamonds still name keyframes of the selected clips. */
function keyframeFlags(): KeyframeFlags {
  if (keyframeSelectionStore.getState().marks.length === 0) return NO_KEYFRAMES;
  return { keyframesSelected: selectedKeyframeRefs().length > 0 };
}

type CaptionStoreState = ReturnType<typeof useCaptionStore.getState>;

function captionFlags(s: CaptionStoreState): CaptionFlags {
  return { canSplitCaption: s.caret !== null };
}

function connectorFlags(s: ReturnType<typeof useMcpStore.getState>): ConnectorFlags {
  return { aiConnector: s.status?.enabled ?? false };
}

/** File → Export subtitles…: the captions panel's track as SRT. */
function exportPanelSubtitles(): void {
  const tracks = useProjectStore.getState().state?.project.tracks ?? [];
  const track = pickTrack(tracks, useCaptionStore.getState().track);
  if (track) void exportSubtitles(track.id, "srt");
}

/** The current context, for the keyboard handler (outside React). */
export function currentActionContext(): ActionContext {
  const state = useProjectStore.getState().state;
  const selection = selectionStore.getState();
  return actionContext(
    state,
    uiFlags(useUiStore.getState()),
    selectionFlags(selection),
    clipFlags(state, selection.clips),
    playbackFlags(playheadStore.getState()),
    previewFlags(usePreviewStore.getState()),
    captionFlags(useCaptionStore.getState()),
    keyframeFlags(),
    connectorFlags(useMcpStore.getState()),
  );
}

/** The context for components; re-renders only when one of its fields changes. */
export function useActionContext(): ActionContext {
  const flags = useUiStore(useShallow(uiFlags));
  const selection = useStore(selectionStore, useShallow(selectionFlags));
  const selected = useStore(selectionStore, (s) => s.clips);
  // Shallow-compared, so a project change (a drag update) re-renders only when a flag changes.
  const clips = useProjectStore(useShallow((s) => sharedClipFlags(s.state, selected)));
  const project = useProjectStore(useShallow((s) => actionContext(s.state)));
  // Shallow-compared too: playback ticks re-render only on play/pause and loop changes.
  const playback = useStore(playheadStore, useShallow(playbackFlags));
  const preview = usePreviewStore(useShallow(previewFlags));
  const captions = useCaptionStore(useShallow(captionFlags));
  // Re-evaluated on keyframe-selection and project changes (a deleted keyframe unselects it).
  useStore(keyframeSelectionStore, (s) => s.marks);
  const keyframes = useProjectStore(useShallow(() => keyframeFlags()));
  const connector = useMcpStore(useShallow(connectorFlags));
  return {
    ...project,
    ...flags,
    ...selection,
    ...clips,
    ...playback,
    ...preview,
    ...captions,
    ...keyframes,
    ...connector,
  };
}

export function getAction(id: ActionId, actions: readonly Action[] = ACTIONS): Action {
  const action = actions.find((a) => a.id === id);
  if (!action) throw new Error(`unregistered action ${id}`);
  return action;
}

export function isEnabled(action: Action, ctx: ActionContext): boolean {
  // While a voiceover take runs, only the Voiceover panel's Stop acts (design `audio-basics.md` §6.4).
  if (ctx.recording) return false;
  return action.enabled?.(ctx) ?? true;
}

export function actionLabel(action: Action, ctx: ActionContext): string {
  return action.menuLabel?.(ctx) ?? action.label;
}

/**
 * Display text of a key combination: `"Ctrl+Shift+S"` on Windows, `"⇧⌘S"` on macOS (glyphs, no
 * separator, modifiers in Apple's ⌃⌥⇧⌘ order; only âŚ, âŚĄ and âŚ occur in bindings).
 */
export function bindingLabel(binding: KeyBinding): string {
  const mac = isMac();
  const keys = mac ? { ...t.keys, ...t.keys.mac } : t.keys;
  const named: Record<string, string> = {
    " ": keys.space,
    Enter: keys.enter,
    Escape: keys.escape,
    Delete: keys.delete,
    ArrowLeft: keys.left,
    ArrowRight: keys.right,
    ArrowUp: keys.up,
    ArrowDown: keys.down,
    Home: keys.home,
    End: keys.end,
  };
  const key = named[binding.key] ?? (binding.key.length === 1 ? binding.key.toUpperCase() : binding.key);
  const parts = mac
    ? [binding.alt && keys.alt, binding.shift === true && keys.shift, binding.mod && t.keys.mac.mod, key]
    : [binding.mod && t.keys.ctrl, binding.alt && keys.alt, binding.shift === true && keys.shift, key];
  return parts.filter((part) => typeof part === "string").join(mac ? "" : t.keys.separator);
}

/** The shortcut modifier on its own, for hints such as "Ctrl + wheel": Ctrl, or ⌘ on macOS. */
export function modKeyLabel(): string {
  return isMac() ? t.keys.mac.mod : t.keys.ctrl;
}

/** Display text of an action's main shortcut; empty when it has none. */
export function shortcutLabel(action: Action): string {
  const first = action.shortcuts?.[0];
  return first ? bindingLabel(first) : "";
}

/** Tooltip for a button that runs an action, e.g. "Undo Add Track (Ctrl+Z)". */
export function actionTooltip(action: Action, ctx: ActionContext): string {
  return t.tooltip(actionLabel(action, ctx), shortcutLabel(action));
}

export type MenuItemView =
  | { kind: "separator" }
  | {
      kind: "action";
      id: ActionId;
      label: string;
      shortcut: string;
      disabled: boolean;
      /** `undefined` for an action that is not a toggle. */
      checked: boolean | undefined;
    };

export type SubmenuView = { kind: "submenu"; id: Submenu["id"]; label: string; items: MenuItemView[] };

export type MenuView = { id: Menu["id"]; label: string; items: (MenuItemView | SubmenuView)[] };

/** What the main menu shows for `ctx`. */
export function menuModel(
  ctx: ActionContext,
  menus: readonly Menu[] = MENUS,
  actions: readonly Action[] = ACTIONS,
): MenuView[] {
  const entry = (item: MenuEntry): MenuItemView => {
    if (item === SEPARATOR) return { kind: "separator" };
    const action = getAction(item, actions);
    return {
      kind: "action",
      id: action.id,
      label: actionLabel(action, ctx),
      shortcut: shortcutLabel(action),
      disabled: !isEnabled(action, ctx),
      checked: action.checked?.(ctx),
    };
  };
  return menus.map((menu) => ({
    id: menu.id,
    label: menu.label,
    items: menu.items.map((item) =>
      typeof item === "string"
        ? entry(item)
        : { kind: "submenu", id: item.id, label: item.label, items: item.items.map(entry) },
    ),
  }));
}

export type ShortcutGroup = {
  id: Menu["id"];
  label: string;
  rows: { id: ActionId; label: string; keys: string[] }[];
};

/**
 * Every action with a shortcut, grouped by the first menu that lists it, in menu order. Empty
 * groups are left out.
 */
export function shortcutGroups(
  menus: readonly Menu[] = MENUS,
  actions: readonly Action[] = ACTIONS,
): ShortcutGroup[] {
  const seen = new Set<ActionId>();
  const groups: ShortcutGroup[] = [];
  for (const menu of menus) {
    const rows: ShortcutGroup["rows"] = [];
    for (const item of menuActions(menu)) {
      if (seen.has(item)) continue;
      seen.add(item);
      const action = getAction(item, actions);
      if (!action.shortcuts?.length) continue;
      rows.push({ id: action.id, label: action.label, keys: action.shortcuts.map(bindingLabel) });
    }
    if (rows.length > 0) groups.push({ id: menu.id, label: menu.label, rows });
  }
  return groups;
}
