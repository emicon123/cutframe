/**
 * The installed effect packages, fetched once per session (`list_effects` is synchronous and the
 * catalog is immutable, design `effects.md` §6), and the favourites that live in preferences
 * (F2.46).
 */
import { create } from "zustand";

import { commands, type EffectInfo_Serialize } from "@/bindings";
import {
  loadPreferences,
  savePreferences,
  usePreferencesStore,
} from "@/features/preferences/preferencesStore";
import { logError } from "@/ipc/errors";

import { withFavorite } from "./effects";

type LoadStatus = "idle" | "loading" | "ready" | "failed";

type LibraryStore = {
  /** `null` until the first successful call. */
  effects: EffectInfo_Serialize[] | null;
  status: LoadStatus;
  load: () => Promise<void>;
};

export const useLibraryStore = create<LibraryStore>()((set, get) => ({
  effects: null,
  status: "idle",
  load: async () => {
    const { status } = get();
    if (status === "loading" || status === "ready") return;
    set({ status: "loading" });
    try {
      const effects = await commands.listEffects();
      set({ effects, status: "ready" });
    } catch (error) {
      logError(error);
      set({ status: "failed" });
    }
  },
}));

/** A failed load retries on demand (the panel's Retry button). */
export function retryEffects(): void {
  useLibraryStore.setState({ status: "idle" });
  void useLibraryStore.getState().load();
}

/**
 * Stars or unstars `id` in the preferences and stores what Rust put in effect. The full object is
 * sent (`setPreferences` semantics); a failed load or save is logged and changes nothing.
 */
export async function toggleFavoriteEffect(id: string): Promise<void> {
  let preferences = usePreferencesStore.getState().preferences;
  if (preferences === null) preferences = await loadPreferences();
  if (preferences === null) return;
  try {
    await savePreferences({
      ...preferences,
      favoriteEffects: withFavorite(preferences.favoriteEffects, id),
    });
  } catch (error) {
    logError(error);
  }
}
