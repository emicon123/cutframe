import { create } from "zustand";

import type { MediaKind } from "@/bindings";
import type { MediaSortKey, SortDirection } from "@/features/media-bin/browse";

export type MediaLayout = "grid" | "list";
export type MediaSearch = "name" | "content";

/** What fills the window: the home screen (recent projects) or the editor (design `home-screen.md` §7). */
export type View = "home" | "editor";

/** The collapsible side panels that menu actions toggle. */
export type PanelKey = "mediaBin" | "inspector";

/** The tabs of the left panel: the media bin, the effect library, the captions panel and *Auto*. */
export type LeftTab = "media" | "library" | "captions" | "auto";

/** The tabs of the Preferences dialog. */
export type PreferencesTab =
  "general" | "editing" | "audio" | "performance" | "integrations" | "cache" | "shortcuts";

/** What the *Auto* tab shows (F4.12, F4.13). */
export type AutoMode = "highlights" | "edit";

const SNAPPING_KEY = "timeline.snapping.v1";
const SKIMMING_KEY = "timeline.skimming.v1";
const TRACK_HEIGHT_KEY = "timeline.trackHeight.v1";
const THUMBNAIL_KEY = "timeline.thumbnailSize.v1";
const RIPPLE_TRIM_KEY = "timeline.rippleTrim.v1";

/** Track height in CSS px (F2.93): compact lanes or roomy ones. */
export const MIN_TRACK_HEIGHT = 32;
export const MAX_TRACK_HEIGHT = 120;
export const DEFAULT_TRACK_HEIGHT = 56;

/** Filmstrip height as a fraction of the clip body (F2.93). */
export const MIN_THUMBNAIL_SIZE = 0.4;
export const MAX_THUMBNAIL_SIZE = 1;

/**
 * The timeline snapping and skimming toggles are per-user UI preferences in `localStorage`, like
 * the panel layout (design `preferences.md` §6): they have no meaning in Rust. Blocked storage
 * means "on".
 */
function readToggle(key: string): boolean {
  try {
    return window.localStorage.getItem(key) !== "off";
  } catch {
    return true;
  }
}

function writeToggle(key: string, on: boolean) {
  try {
    window.localStorage.setItem(key, on ? "on" : "off");
  } catch {
    // Blocked storage: the choice lasts for this session only.
  }
}

/** A persisted number, clamped to `min..max`; `fallback` when storage is blocked or empty. */
function readNumber(key: string, min: number, max: number, fallback: number): number {
  try {
    const raw = window.localStorage.getItem(key);
    if (raw === null) return fallback;
    const value = Number(raw);
    return Number.isFinite(value) ? Math.min(max, Math.max(min, value)) : fallback;
  } catch {
    return fallback;
  }
}

function writeNumber(key: string, value: number) {
  try {
    window.localStorage.setItem(key, String(value));
  } catch {
    // Blocked storage: the choice lasts for this session only.
  }
}

/** Editor layout and dialog toggles opened from the main menu or a shortcut. Not part of the model. */
type UiStore = {
  view: View;
  /**
   * `false` until startup has fetched the first state and opened the launch path (if any), so a
   * project double-clicked in Explorer opens without the home screen flashing first.
   */
  started: boolean;
  historyPanelOpen: boolean;
  shortcutsOpen: boolean;
  projectSettingsOpen: boolean;
  /** File → Project versions… (F3.59). */
  versionsOpen: boolean;
  /** Media panel view: grid of thumbnails or a dense list. */
  mediaLayout: MediaLayout;
  /** What the search box of the media panel looks at: file names or what the media shows (F4.22). */
  mediaSearch: MediaSearch;
  mediaSort: MediaSortKey;
  mediaSortDirection: SortDirection;
  /** Kinds the media panel shows; empty shows all. */
  mediaKinds: MediaKind[];
  preferencesOpen: boolean;
  /** The tab the Preferences dialog opens on. */
  preferencesTab: PreferencesTab;
  /** Help → About (F0.10). */
  aboutOpen: boolean;
  /** Mirrors the panels' collapsed state (the panels own it), for the View menu check marks. */
  collapsedPanels: Readonly<Record<PanelKey, boolean>>;
  /** Changes when the panel layout is reset, so the panel groups remount with default sizes. */
  layoutVersion: number;
  /** The left panel's tab. */
  leftTab: LeftTab;
  setLeftTab: (tab: LeftTab) => void;
  autoMode: AutoMode;
  setAutoMode: (mode: AutoMode) => void;
  /** Timeline snapping (F1.45); Alt held during a drag bypasses it. */
  snapping: boolean;
  /** Track height in CSS px (F2.93). */
  trackHeight: number;
  /** Filmstrip height as a fraction of the clip body (F2.93). */
  thumbnailSize: number;
  /** Drag a clip edge and move the later clips with it (F2.99). */
  rippleTrim: boolean;
  /** The markers panel under the toolbar (F2.88, F2.89). */
  markersPanelOpen: boolean;
  /** The mixer under the toolbar (F3.24). */
  mixerOpen: boolean;
  /** Bumped by "Rename clip" so the Inspector focuses its clip name field (F2.92). */
  renameClipRequest: number;
  /** Set by "Read aloud…" in the clip menu until the Inspector shows that section (F3.09). */
  readAloudRequested: boolean;
  /** The Voiceover panel takes the inspector column (F2.78). */
  voiceoverOpen: boolean;
  /**
   * A voiceover take is counting down or recording: the timeline, menus and shortcuts other than
   * Stop are disabled (design `audio-basics.md` §6.4). Set by the voiceover controller.
   */
  recording: boolean;
  setVoiceoverOpen: (open: boolean) => void;
  setRecording: (recording: boolean) => void;
  setSnapping: (on: boolean) => void;
  /** Hover skimming on the timeline (F1.55): the preview shows the frame under the pointer. */
  skimming: boolean;
  setSkimming: (on: boolean) => void;
  setTrackHeight: (height: number) => void;
  setThumbnailSize: (size: number) => void;
  setRippleTrim: (on: boolean) => void;
  setMarkersPanelOpen: (open: boolean) => void;
  setMixerOpen: (open: boolean) => void;
  requestClipRename: () => void;
  setReadAloudRequested: (requested: boolean) => void;
  /** Set by "Beats…" in the clip menu until the Inspector shows that section (F3.20). */
  beatsRequested: boolean;
  setBeatsRequested: (requested: boolean) => void;
  /** "Remove object…" was picked in the clip menu; the inspector's section comes into view and clears it. */
  removalRequested: boolean;
  setRemovalRequested: (requested: boolean) => void;
  /** The same for "Remove background" in the AI menu (F4.01). */
  cutoutRequested: boolean;
  setCutoutRequested: (requested: boolean) => void;
  /** The same for "Retouch…" (F4.07, F4.08). */
  retouchRequested: boolean;
  setRetouchRequested: (requested: boolean) => void;
  /** The same for "Upscale…" (F4.05). */
  upscaleRequested: boolean;
  setUpscaleRequested: (requested: boolean) => void;
  setView: (view: View) => void;
  setStarted: () => void;
  setHistoryPanelOpen: (open: boolean) => void;
  setShortcutsOpen: (open: boolean) => void;
  setProjectSettingsOpen: (open: boolean) => void;
  setVersionsOpen: (open: boolean) => void;
  /** Opens on the General tab. */
  setPreferencesOpen: (open: boolean) => void;
  showPreferencesTab: (tab: PreferencesTab) => void;
  setAboutOpen: (open: boolean) => void;
  setPanelCollapsed: (panel: PanelKey, collapsed: boolean) => void;
  bumpLayoutVersion: () => void;
  setMediaLayout: (layout: MediaLayout) => void;
  setMediaSearch: (search: MediaSearch) => void;
  setMediaSort: (sort: MediaSortKey, direction: SortDirection) => void;
  setMediaKinds: (kinds: MediaKind[]) => void;
};

export const useUiStore = create<UiStore>()((set) => ({
  view: "home",
  started: false,
  historyPanelOpen: false,
  shortcutsOpen: false,
  projectSettingsOpen: false,
  versionsOpen: false,
  voiceoverOpen: false,
  recording: false,
  setVoiceoverOpen: (voiceoverOpen) => set({ voiceoverOpen }),
  setRecording: (recording) => set({ recording }),
  mediaLayout: "grid",
  mediaSearch: "name",
  mediaSort: "imported",
  mediaSortDirection: "asc",
  mediaKinds: [],
  preferencesOpen: false,
  preferencesTab: "general",
  aboutOpen: false,
  collapsedPanels: { mediaBin: false, inspector: false },
  layoutVersion: 0,
  leftTab: "media",
  setLeftTab: (leftTab) => set({ leftTab }),
  autoMode: "highlights",
  setAutoMode: (autoMode) => set({ autoMode }),
  snapping: readToggle(SNAPPING_KEY),
  trackHeight: readNumber(TRACK_HEIGHT_KEY, MIN_TRACK_HEIGHT, MAX_TRACK_HEIGHT, DEFAULT_TRACK_HEIGHT),
  thumbnailSize: readNumber(THUMBNAIL_KEY, MIN_THUMBNAIL_SIZE, MAX_THUMBNAIL_SIZE, MAX_THUMBNAIL_SIZE),
  rippleTrim: readNumber(RIPPLE_TRIM_KEY, 0, 1, 0) === 1,
  markersPanelOpen: false,
  mixerOpen: false,
  renameClipRequest: 0,
  readAloudRequested: false,
  setSnapping: (snapping) => {
    writeToggle(SNAPPING_KEY, snapping);
    set({ snapping });
  },
  skimming: readToggle(SKIMMING_KEY),
  setSkimming: (skimming) => {
    writeToggle(SKIMMING_KEY, skimming);
    set({ skimming });
  },
  setTrackHeight: (height) => {
    const next = Math.min(MAX_TRACK_HEIGHT, Math.max(MIN_TRACK_HEIGHT, Math.round(height)));
    writeNumber(TRACK_HEIGHT_KEY, next);
    set({ trackHeight: next });
  },
  setThumbnailSize: (size) => {
    const next = Math.min(MAX_THUMBNAIL_SIZE, Math.max(MIN_THUMBNAIL_SIZE, size));
    writeNumber(THUMBNAIL_KEY, next);
    set({ thumbnailSize: next });
  },
  setRippleTrim: (on) => {
    writeNumber(RIPPLE_TRIM_KEY, on ? 1 : 0);
    set({ rippleTrim: on });
  },
  setMarkersPanelOpen: (markersPanelOpen) => set({ markersPanelOpen }),
  setMixerOpen: (mixerOpen) => set({ mixerOpen }),
  setReadAloudRequested: (readAloudRequested) => set({ readAloudRequested }),
  beatsRequested: false,
  setBeatsRequested: (beatsRequested) => set({ beatsRequested }),
  removalRequested: false,
  setRemovalRequested: (removalRequested) => set({ removalRequested }),
  cutoutRequested: false,
  setCutoutRequested: (cutoutRequested) => set({ cutoutRequested }),
  retouchRequested: false,
  setRetouchRequested: (retouchRequested) => set({ retouchRequested }),
  upscaleRequested: false,
  setUpscaleRequested: (upscaleRequested) => set({ upscaleRequested }),
  requestClipRename: () => set((s) => ({ renameClipRequest: s.renameClipRequest + 1 })),
  setView: (view) => set({ view }),
  setStarted: () => set({ started: true }),
  setHistoryPanelOpen: (historyPanelOpen) => set({ historyPanelOpen }),
  setShortcutsOpen: (shortcutsOpen) => set({ shortcutsOpen }),
  setProjectSettingsOpen: (projectSettingsOpen) => set({ projectSettingsOpen }),
  setVersionsOpen: (versionsOpen) => set({ versionsOpen }),
  setPreferencesOpen: (preferencesOpen) => set({ preferencesOpen, preferencesTab: "general" }),
  showPreferencesTab: (preferencesTab) => set({ preferencesOpen: true, preferencesTab }),
  setAboutOpen: (aboutOpen) => set({ aboutOpen }),
  setPanelCollapsed: (panel, collapsed) =>
    set((s) =>
      s.collapsedPanels[panel] === collapsed
        ? s
        : { collapsedPanels: { ...s.collapsedPanels, [panel]: collapsed } },
    ),
  bumpLayoutVersion: () => set((s) => ({ layoutVersion: s.layoutVersion + 1 })),
  setMediaLayout: (mediaLayout) => set({ mediaLayout }),
  setMediaSearch: (mediaSearch) => set({ mediaSearch }),
  setMediaSort: (mediaSort, mediaSortDirection) => set({ mediaSort, mediaSortDirection }),
  setMediaKinds: (mediaKinds) => set({ mediaKinds }),
}));
