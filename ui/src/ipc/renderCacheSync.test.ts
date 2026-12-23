import { afterEach, describe, expect, it, vi } from "vitest";

import { events, mockCommands, type RenderCacheState, type RenderCacheView } from "@/bindings";
import { initialRenderCacheState, renderCacheStore } from "@/stores/renderCacheStore";

import { startRenderCacheSync } from "./renderCacheSync";

let stop: (() => void) | undefined;

afterEach(() => {
  stop?.();
  stop = undefined;
  renderCacheStore.setState(initialRenderCacheState);
});

const view = (projectRevision: number, state: RenderCacheState): RenderCacheView => ({
  projectRevision,
  ranges: [{ start: 0, end: 10, state }],
});
const current = () => renderCacheStore.getState().view?.ranges[0]?.state;

describe("startRenderCacheSync", () => {
  it("fetches the view, then follows the event", async () => {
    mockCommands({ getRenderCache: () => view(1, "needed") });
    stop = startRenderCacheSync();
    await vi.waitFor(() => expect(current()).toBe("needed"));
    await events.renderCacheChanged.emit(view(1, "ready"));
    await vi.waitFor(() => expect(current()).toBe("ready"));
  });

  it("keeps an event that arrives before the first answer of the same revision", async () => {
    let answer: (value: RenderCacheView) => void = () => undefined;
    const getRenderCache = vi.fn(() => new Promise<RenderCacheView>((resolve) => (answer = resolve)));
    mockCommands({ getRenderCache });
    stop = startRenderCacheSync();
    await vi.waitFor(() => expect(getRenderCache).toHaveBeenCalled());
    await events.renderCacheChanged.emit(view(1, "ready"));
    await vi.waitFor(() => expect(current()).toBe("ready"));
    answer(view(1, "rendering"));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(current()).toBe("ready");
  });
});
