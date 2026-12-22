import { afterEach, describe, expect, it } from "vitest";

import { initialProxyState, useProxyStore } from "./proxyStore";

afterEach(() => useProxyStore.setState(initialProxyState));

describe("proxyStore", () => {
  it("replaces all states and drops ones that are not newer", () => {
    const { applyStates } = useProxyStore.getState();
    applyStates({
      revision: 3,
      media: [
        { id: "a", state: "ready" },
        { id: "b", state: "none" },
      ],
    });
    applyStates({ revision: 2, media: [{ id: "a", state: "queued" }] });
    expect(useProxyStore.getState().states).toEqual({ a: "ready", b: "none" });
    applyStates({ revision: 4, media: [{ id: "b", state: "generating" }] });
    expect(useProxyStore.getState().states).toEqual({ b: "generating" });
  });
});
