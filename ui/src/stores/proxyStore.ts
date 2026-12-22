import { create } from "zustand";

import type { MediaId, ProxyState, ProxyStates } from "@/bindings";

export type ProxyStoreState = {
  /** Of the applied states; `null` before the first ones. */
  revision: number | null;
  /** By media id. An item without an entry cannot have a proxy (no preview engine). */
  states: Readonly<Record<MediaId, ProxyState>>;
  /** How many visible preview layers are drawn from proxies now (the "Proxy" badge). */
  layers: number;
};

export const initialProxyState: ProxyStoreState = { revision: null, states: {}, layers: 0 };

type ProxyStore = ProxyStoreState & {
  /** Takes over the states of all media, unless newer (or the same) ones were applied before. */
  applyStates: (next: ProxyStates) => void;
  setLayers: (layers: number) => void;
};

/** Mirror of Rust's proxies: smaller copies of heavy media for the preview (`performance.md` §4.5). */
export const useProxyStore = create<ProxyStore>()((set) => ({
  ...initialProxyState,
  applyStates: ({ revision, media }) =>
    set((state) => {
      if (state.revision !== null && revision <= state.revision) return state;
      return { revision, states: Object.fromEntries(media.map((item) => [item.id, item.state])) };
    }),
  setLayers: (layers) => set({ layers }),
}));
