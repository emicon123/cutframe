/**
 * The user's saved `adjust` presets (F2.35, addendum §F). They live in app data, not in the
 * project, and are not part of undo: every save or delete returns the new list, which replaces
 * the store's. Failures show the usual error toast.
 */
import { create } from "zustand";

import { commands, type ClipId, type EffectInstanceRef, type UserPreset } from "@/bindings";
import { run } from "@/stores/appStore";
import { playheadStore } from "@/stores/playheadStore";

type PresetStore = {
  /** `null` until the first successful `listPresets`. */
  presets: UserPreset[] | null;
  loading: boolean;
};

export const usePresetStore = create<PresetStore>()(() => ({ presets: null, loading: false }));

/** Loads the list once per session (the Adjust tab calls it when it shows). */
export async function loadPresets(): Promise<void> {
  const { presets, loading } = usePresetStore.getState();
  if (presets !== null || loading) return;
  usePresetStore.setState({ loading: true });
  const list = await run(commands.listPresets());
  usePresetStore.setState({ loading: false, ...(list ? { presets: list } : {}) });
}

/** Saves `source`'s static values at the playhead as `name`. Resolves whether it was saved. */
export async function savePreset(source: EffectInstanceRef, name: string): Promise<boolean> {
  const list = await run(commands.savePreset(source, playheadStore.getState().time, name));
  if (!list) return false;
  usePresetStore.setState({ presets: list });
  return true;
}

export async function deletePreset(id: string): Promise<void> {
  const list = await run(commands.deletePreset(id));
  if (list) usePresetStore.setState({ presets: list });
}

/** Applies preset `id` to the clips (replaces their `adjust`; one undo step). */
export function applyPreset(clips: readonly ClipId[], id: string): void {
  void run(commands.applyPreset([...clips], id));
}
