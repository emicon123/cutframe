import { afterEach, describe, expect, it } from "vitest";

import { projectState } from "@/features/inspector/testProject";
import { dialogQueue } from "@/lib/dialogs";
import { playheadStore } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { applyRenderCache, initialRenderCacheState, renderCacheStore } from "@/stores/renderCacheStore";

import { installE2EHooks } from "./hooks";

afterEach(() => {
  delete window.__cutframeE2E;
  useProjectStore.setState({ state: null });
  renderCacheStore.setState(initialRenderCacheState);
});

describe("installE2EHooks", () => {
  it("exposes the dialog queue, the model snapshot and the playhead on window", () => {
    installE2EHooks();
    const hooks = window.__cutframeE2E;
    expect(hooks?.version).toBe(1);
    expect(hooks?.dialogs).toBe(dialogQueue);
    expect(hooks?.snapshot()).toBeNull();

    const state = projectState([]);
    useProjectStore.getState().apply(state);
    expect(hooks?.snapshot()).toBe(state);

    playheadStore.setState({ time: 1234, state: "playing", rate: 1 });
    expect(hooks?.playhead()).toEqual({ time: 1234, state: "playing", rate: 1 });
  });

  it("exposes the render cache as the strip shows it", () => {
    installE2EHooks();
    const hooks = window.__cutframeE2E;
    expect(hooks?.renderCache()).toBeNull();
    useProjectStore.getState().apply(projectState([], 3));
    const ranges = [{ start: 0, end: 10, state: "ready" as const }];
    applyRenderCache({ projectRevision: 3, ranges });
    expect(hooks?.renderCache()).toEqual({ projectRevision: 3, stale: false, ranges });
    useProjectStore.getState().apply({ ...projectState([], 4), dirty: true });
    expect(hooks?.renderCache()).toEqual({ projectRevision: 3, stale: true, ranges });
  });
});
