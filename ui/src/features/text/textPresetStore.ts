/**
 * The user's saved text styles (F2.17, design `text-advanced.md` §6.3): app data in Rust's
 * `presets.json`, the same in every project and not undoable. Listed once on first use; saving
 * and deleting replace the list with the one Rust returns.
 */
import { create } from "zustand";

import { type ClipId, commands, type TextPreset } from "@/bindings";
import { run } from "@/stores/appStore";

type TextPresetStore = {
  /** `null` until the first `listTextPresets` answered. */
  presets: TextPreset[] | null;
};

export const useTextPresetStore = create<TextPresetStore>()(() => ({ presets: null }));

let loading: Promise<void> | null = null;

/** Fetches the list once (again after `resetTextPresets`). */
export function loadTextPresets(): Promise<void> {
  if (useTextPresetStore.getState().presets !== null) return Promise.resolve();
  loading ??= run(commands.listTextPresets()).then((presets) => {
    loading = null;
    if (presets) useTextPresetStore.setState({ presets });
  });
  return loading;
}

/** Saves the style of title `clip` as `name`; `false` when Rust refused it (reported). */
export async function saveTextPreset(clip: ClipId, name: string): Promise<boolean> {
  const presets = await run(commands.saveTextPreset(clip, name));
  if (!presets) return false;
  useTextPresetStore.setState({ presets });
  return true;
}

export async function deleteTextPreset(id: string): Promise<void> {
  const presets = await run(commands.deleteTextPreset(id));
  if (presets) useTextPresetStore.setState({ presets });
}

/** Tests: forget the list. */
export function resetTextPresets(): void {
  loading = null;
  useTextPresetStore.setState({ presets: null });
}
