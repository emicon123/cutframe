import { afterEach, describe, expect, it, vi } from "vitest";

import { events, mockCommands, type ProxyState, type ProxyStates } from "@/bindings";
import { initialProxyState, useProxyStore } from "@/stores/proxyStore";

import { startProxySync } from "./proxySync";

let stop: (() => void) | undefined;

afterEach(() => {
  stop?.();
  stop = undefined;
  useProxyStore.setState(initialProxyState);
});

const states = (revision: number, state: ProxyState): ProxyStates => ({
  revision,
  media: [{ id: "a", state }],
});

const current = () => useProxyStore.getState().states.a;

describe("startProxySync", () => {
  it("fetches the states, then follows both events", async () => {
    mockCommands({ getProxyStates: () => states(1, "queued") });
    stop = startProxySync();
    await vi.waitFor(() => expect(current()).toBe("queued"));
    await events.proxyStatesChanged.emit(states(2, "ready"));
    await vi.waitFor(() => expect(current()).toBe("ready"));
    await events.proxyLayersChanged.emit(1);
    await vi.waitFor(() => expect(useProxyStore.getState().layers).toBe(1));
  });

  it("keeps an event that arrives before the older first answer", async () => {
    let answer: (value: ProxyStates) => void = () => undefined;
    const getProxyStates = vi.fn(() => new Promise<ProxyStates>((resolve) => (answer = resolve)));
    mockCommands({ getProxyStates });
    stop = startProxySync();
    await vi.waitFor(() => expect(getProxyStates).toHaveBeenCalled());
    await events.proxyStatesChanged.emit(states(2, "ready"));
    await vi.waitFor(() => expect(current()).toBe("ready"));
    answer(states(1, "none"));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(current()).toBe("ready");
  });
});
