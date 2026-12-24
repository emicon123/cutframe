import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { projectState } from "@/features/inspector/testProject";
import { useProjectStore } from "@/stores/projectStore";

import { coalesced, followProject } from "./projectQuery";

let frames: (() => void)[];
const frame = () => {
  for (const run of frames.splice(0)) run();
};
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  frames = [];
  vi.stubGlobal("requestAnimationFrame", (run: () => void) => frames.push(run));
  vi.stubGlobal("cancelAnimationFrame", () => (frames = []));
});

afterEach(() => {
  useProjectStore.setState({ state: null });
  vi.unstubAllGlobals();
});

describe("coalesced", () => {
  it("runs once per frame, and once more for triggers during a run", async () => {
    let finish = () => {};
    const task = vi.fn(() => new Promise<void>((resolve) => (finish = resolve)));
    const query = coalesced(task);
    query.trigger();
    query.trigger();
    frame();
    expect(task).toHaveBeenCalledTimes(1);
    query.trigger();
    query.trigger();
    frame();
    expect(task).toHaveBeenCalledTimes(1);
    finish();
    await settle();
    frame();
    expect(task).toHaveBeenCalledTimes(2);
    finish();
    await settle();
    frame();
    expect(task).toHaveBeenCalledTimes(2);
  });

  it("goes on after a failed run and stops when told to", async () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    const task = vi.fn(() => Promise.reject(new Error("no")));
    const query = coalesced(task);
    query.trigger();
    frame();
    await settle();
    query.trigger();
    frame();
    expect(task).toHaveBeenCalledTimes(2);
    query.trigger();
    query.stop();
    await settle();
    frame();
    expect(task).toHaveBeenCalledTimes(2);
  });
});

describe("followProject", () => {
  it("asks at once and after each project change until it is stopped", () => {
    const query = { trigger: vi.fn(), stop: vi.fn() };
    const stop = followProject(query);
    expect(query.trigger).toHaveBeenCalledTimes(1);
    useProjectStore.setState({ state: projectState([], 1) });
    expect(query.trigger).toHaveBeenCalledTimes(2);
    stop();
    useProjectStore.setState({ state: projectState([], 2) });
    expect(query.trigger).toHaveBeenCalledTimes(2);
    expect(query.stop).toHaveBeenCalledOnce();
  });
});
