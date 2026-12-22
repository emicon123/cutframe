import { beforeEach, describe, expect, it } from "vitest";

import type { JobSummary } from "@/bindings";

import { initialJobListState, useJobStore } from "./jobStore";

const summary = (id: string, overrides: Partial<JobSummary> = {}): JobSummary => ({
  id,
  kind: "proxy",
  stage: "makingProxy",
  state: "running",
  progress: null,
  subject: null,
  ...overrides,
});

const store = () => useJobStore.getState();
const ids = () => store().jobs.map((job) => job.id);

beforeEach(() => useJobStore.setState(initialJobListState));

describe("jobStore", () => {
  it("keeps the order of the list", () => {
    store().applyList({ revision: 1, jobs: [summary("b"), summary("a")] });
    expect(ids()).toEqual(["b", "a"]);
    store().applyList({ revision: 2, jobs: [summary("a"), summary("c")] });
    expect(ids()).toEqual(["a", "c"]);
  });

  it("takes a first list with revision 0", () => {
    store().applyList({ revision: 0, jobs: [summary("a")] });
    expect(ids()).toEqual(["a"]);
  });

  it("ignores a stale or repeated revision", () => {
    store().applyList({ revision: 5, jobs: [summary("a")] });
    store().applyProgress({ jobId: "a", stage: "makingProxy", progress: 0.5 });
    const before = store();
    store().applyList({ revision: 4, jobs: [] });
    store().applyList({ revision: 5, jobs: [summary("a", { progress: 0.1 })] });
    expect(store()).toBe(before);
  });

  it("applies progress and stage to the listed job only", () => {
    store().applyList({ revision: 1, jobs: [summary("a"), summary("b")] });
    const b = store().jobs[1];
    store().applyProgress({ jobId: "a", stage: "renderingPreview", progress: 0.25 });
    expect(store().jobs[0]).toMatchObject({ stage: "renderingPreview", progress: 0.25 });
    expect(store().jobs[1]).toBe(b);
  });

  it("ignores progress of an unknown job", () => {
    store().applyList({ revision: 1, jobs: [summary("a")] });
    const before = store();
    store().applyProgress({ jobId: "gone", stage: "makingProxy", progress: 0.5 });
    expect(store()).toBe(before);
  });

  it("remembers a requested cancel across lists", () => {
    store().applyList({ revision: 1, jobs: [summary("a"), summary("b")] });
    store().setCancelling("a", true);
    store().applyList({ revision: 2, jobs: [summary("a"), summary("b")] });
    expect(store().jobs.map((job) => job.cancelling)).toEqual([true, false]);
  });
});
