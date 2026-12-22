import { afterEach, describe, expect, it, vi } from "vitest";

import { events, type JobList_Serialize, mockCommands } from "@/bindings";
import { initialJobListState, useJobStore } from "@/stores/jobStore";

import { startJobListSync } from "./jobListSync";

let stop: (() => void) | undefined;

afterEach(() => {
  stop?.();
  stop = undefined;
  useJobStore.setState(initialJobListState);
});

const list = (revision: number, id: string): JobList_Serialize => ({
  revision,
  jobs: [{ id, kind: "proxy", stage: "makingProxy", state: "running", progress: null, subject: null }],
});

const ids = () => useJobStore.getState().jobs.map((job) => job.id);

describe("startJobListSync", () => {
  it("fetches the list, then follows the events", async () => {
    mockCommands({ listJobs: () => list(1, "a") });
    stop = startJobListSync();
    await vi.waitFor(() => expect(ids()).toEqual(["a"]));
    await events.jobProgress.emit({ jobId: "a", stage: "makingProxy", progress: 0.5 });
    await vi.waitFor(() => expect(useJobStore.getState().jobs[0]?.progress).toBe(0.5));
    await events.jobsChanged.emit(list(2, "b"));
    await vi.waitFor(() => expect(ids()).toEqual(["b"]));
  });

  it("keeps an event that arrives before the older first list", async () => {
    let answer: (value: JobList_Serialize) => void = () => undefined;
    const listJobs = vi.fn(() => new Promise<JobList_Serialize>((resolve) => (answer = resolve)));
    mockCommands({ listJobs });
    stop = startJobListSync();
    await vi.waitFor(() => expect(listJobs).toHaveBeenCalled());
    await events.jobsChanged.emit(list(2, "new"));
    await vi.waitFor(() => expect(ids()).toEqual(["new"]));
    answer(list(1, "old"));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(ids()).toEqual(["new"]);
  });
});
