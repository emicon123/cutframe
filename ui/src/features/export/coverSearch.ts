/**
 * Cover suggestions in the export dialog (F4.21, design `auto-enhance-cover.md` §3): the search
 * (`suggestCovers` → `cover-suggestion-report` → `job-finished`) and what it found.
 */
import { create } from "zustand";

import {
  commands,
  type CoverSuggestion,
  type CoverSuggestionReport,
  events,
  type ExportRange,
  type JobId,
  type JobProgress_Deserialize,
} from "@/bindings";
import { describeError, logError } from "@/ipc/errors";
import { waitForJob } from "@/ipc/jobResults";
import { useAppStore } from "@/stores/appStore";

export type CoverSuggestionState = {
  /** The running search; `id` is `null` until Rust has answered. */
  search: { id: JobId | null; progress: number | null } | null;
  /** The last finished search; no covers when every frame was black, empty or blurred. */
  found: { job: JobId; covers: readonly CoverSuggestion[] } | null;
  error: string | null;
};

const INITIAL: CoverSuggestionState = { search: null, found: null, error: null };

export const useCoverSuggestionStore = create<CoverSuggestionState>()(() => INITIAL);

/** Reports by job, kept until the job's `job-finished` is handled. */
const reports = new Map<JobId, readonly CoverSuggestion[]>();

/** The report arrives just before its job's `job-finished`. */
export function rememberCovers(report: CoverSuggestionReport): void {
  reports.set(report.jobId, report.covers);
}

export function coverSearchProgress(event: JobProgress_Deserialize): void {
  const { search } = useCoverSuggestionStore.getState();
  if (!search || search.id !== event.jobId) return;
  useCoverSuggestionStore.setState({ search: { ...search, progress: event.progress ?? null } });
}

/** Looks for covers in `range` (`null`: the whole timeline). */
export async function suggestCovers(range: ExportRange | null): Promise<void> {
  const search = { id: null, progress: null };
  useCoverSuggestionStore.setState({ search, error: null });
  /** The dialog is still open and shows this search. */
  const fail = (error: unknown) => {
    logError(error);
    useCoverSuggestionStore.setState({ search: null, error: describeError(error) });
  };
  let id: JobId;
  try {
    id = await commands.suggestCovers(range);
  } catch (error) {
    if (useCoverSuggestionStore.getState().search === search) fail(error);
    return;
  }
  if (useCoverSuggestionStore.getState().search !== search) {
    // The dialog was closed meanwhile.
    commands.cancelJob(id).catch(logError);
    return;
  }
  useCoverSuggestionStore.setState({ search: { id, progress: null } });
  const { error } = await waitForJob(id);
  const covers = reports.get(id);
  reports.delete(id);
  if (useCoverSuggestionStore.getState().search?.id !== id) return;
  if (error?.kind === "cancelled") {
    useCoverSuggestionStore.setState({ search: null });
  } else if (error) {
    fail(error);
  } else {
    useCoverSuggestionStore.setState({ search: null, found: { job: id, covers: covers ?? [] } });
  }
}

/** Forgets what was found and stops a running search (the dialog closed). */
export function resetCoverSuggestions(): void {
  const { search } = useCoverSuggestionStore.getState();
  useCoverSuggestionStore.setState(INITIAL);
  if (search?.id != null) commands.cancelJob(search.id).catch(logError);
}

/** Feeds progress and reports into the store while the dialog is open. Returns the clean-up. */
export function startCoverSuggestionSync(): () => void {
  const subscriptions = [
    events.jobProgress.listen((e) => coverSearchProgress(e.payload)),
    events.coverSuggestionReport.listen((e) => rememberCovers(e.payload)),
  ];
  for (const subscription of subscriptions) subscription.catch(useAppStore.getState().reportError);
  return () => {
    resetCoverSuggestions();
    for (const subscription of subscriptions) {
      void subscription.then((stop) => stop()).catch(() => undefined);
    }
  };
}
