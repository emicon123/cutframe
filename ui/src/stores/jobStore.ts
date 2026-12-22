import { create } from "zustand";

import type { JobId, JobList, JobProgress, JobStage, JobState, JobSummary } from "@/bindings";

/** One unfinished job, as the jobs menu shows it. */
export type Job = {
  id: JobId;
  stage: JobStage;
  state: JobState;
  /** 0..=1, or `null` while the amount of work is not known. */
  progress: number | null;
  /** What the job works on, e.g. a file name. Data, not UI text. */
  subject: string | null;
  /** The user asked to cancel; the job stays listed until Rust drops it. */
  cancelling: boolean;
};

export type JobListState = {
  /** Of the applied list; `null` before the first one. */
  revision: number | null;
  /** In start order. */
  jobs: Job[];
};

export const initialJobListState: JobListState = { revision: null, jobs: [] };

type JobStore = JobListState & {
  /** Takes over a whole list from Rust, unless a newer (or the same) one was applied before. */
  applyList: (list: JobList) => void;
  /** A job that is not listed is ignored: its first list brings the progress with it. */
  applyProgress: (event: JobProgress) => void;
  setCancelling: (id: JobId, cancelling: boolean) => void;
};

function toJob(summary: JobSummary, cancelling: boolean): Job {
  const { id, stage, state, progress, subject } = summary;
  return { id, stage, state, progress: progress ?? null, subject: subject ?? null, cancelling };
}

/** Changes one job; the same state object when it is not listed, so nothing re-renders. */
function updateJob(state: JobStore, id: JobId, change: Partial<Job>): JobStore | Pick<JobStore, "jobs"> {
  if (!state.jobs.some((job) => job.id === id)) return state;
  return { jobs: state.jobs.map((job) => (job.id === id ? { ...job, ...change } : job)) };
}

/** Mirror of Rust's list of unfinished background jobs (design `performance.md` §3.3). */
export const useJobStore = create<JobStore>()((set) => ({
  ...initialJobListState,
  applyList: (list) =>
    set((state) => {
      if (state.revision !== null && list.revision <= state.revision) return state;
      const cancelling = new Set(state.jobs.filter((job) => job.cancelling).map((job) => job.id));
      return {
        revision: list.revision,
        jobs: list.jobs.map((job) => toJob(job, cancelling.has(job.id))),
      };
    }),
  applyProgress: ({ jobId, stage, progress }) =>
    set((state) => updateJob(state, jobId, { stage, progress: progress ?? null })),
  setCancelling: (id, cancelling) => set((state) => updateJob(state, id, { cancelling })),
}));
