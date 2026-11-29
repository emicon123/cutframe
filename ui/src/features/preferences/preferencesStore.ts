import { create } from "zustand";

import { type CacheInfo, commands } from "@/bindings";
import { LOCALES, localeFor, setLocale } from "@/i18n";
import { logError } from "@/ipc/errors";
import { showToast } from "@/stores/toastStore";

import type { Preferences } from "./preferences";

type PreferencesStore = {
  /** What Rust has in effect; `null` until loaded. Only `setPreferences` changes it. */
  preferences: Preferences | null;
  /** The last `getCacheInfo`/`clearCache` result; `null` until the cache tab asked. */
  cacheInfo: CacheInfo | null;
};

/** Mirror of the Rust preferences (design `preferences.md` §5). Not the project model. */
export const usePreferencesStore = create<PreferencesStore>()(() => ({ preferences: null, cacheInfo: null }));

/** Stores what Rust has in effect; returns whether its language needs a restart to show. */
function applied(preferences: Preferences): boolean {
  usePreferencesStore.setState({ preferences });
  return setLocale(preferences.language);
}

/** Loads the preferences (startup, or a dialog opened before that finished). Logs a failure. */
export async function loadPreferences(): Promise<Preferences | null> {
  try {
    const preferences = await commands.getPreferences();
    applied(preferences);
    return preferences;
  } catch (error) {
    logError(error);
    return null;
  }
}

/**
 * Sends the full preferences object (never a partial one: a missing field takes its Rust default)
 * and stores what Rust put in effect. Rejects with the `IpcError`; nothing changed then.
 */
export async function savePreferences(preferences: Preferences): Promise<Preferences> {
  const saved = await commands.setPreferences(preferences);
  if (applied(saved)) {
    // In the new language: that is the one the user picked and can read.
    const text = LOCALES[localeFor(saved.language)].preferences.general.languageRestart;
    showToast({ tone: "info", text });
  }
  return saved;
}

export async function refreshCacheInfo(): Promise<CacheInfo> {
  const cacheInfo = await commands.getCacheInfo();
  usePreferencesStore.setState({ cacheInfo });
  return cacheInfo;
}

export async function clearCache(): Promise<CacheInfo> {
  const cacheInfo = await commands.clearCache();
  usePreferencesStore.setState({ cacheInfo });
  return cacheInfo;
}
