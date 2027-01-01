import { create } from "zustand";

/**
 * The looks of the app: `kosmos` (the default, task 1340) and `classic`, the violet-grey one the
 * app had before it. Their colours and shapes are tokens in `index.css`.
 */
export const THEMES = ["kosmos", "classic"] as const;
export type Theme = (typeof THEMES)[number];

/**
 * A per-user UI preference in `localStorage`, like the panel layout (design `preferences.md` §6):
 * it has no meaning in Rust, and reading it before the first render avoids a flash of the other theme.
 */
const THEME_KEY = "ui.theme.v1";

function readStored(): Theme {
  try {
    const stored = window.localStorage.getItem(THEME_KEY);
    return THEMES.find((theme) => theme === stored) ?? "kosmos";
  } catch {
    return "kosmos";
  }
}

export const useThemeStore = create<{ theme: Theme }>()(() => ({ theme: readStored() }));

/** Puts the current theme on `<html>`, where `index.css` looks for it. Called before the first render. */
export function applyTheme() {
  document.documentElement.dataset.theme = useThemeStore.getState().theme;
}

/** Switches the theme at once and keeps the choice. */
export function setTheme(theme: Theme) {
  try {
    window.localStorage.setItem(THEME_KEY, theme);
  } catch {
    // Blocked storage: the choice lasts for this session only.
  }
  // The attribute first: subscribers read the new theme's colours from the page.
  document.documentElement.dataset.theme = theme;
  useThemeStore.setState({ theme });
}
