/**
 * Searching the media by what it shows (F4.22, design `content-search.md` §7): what can be searched,
 * the job that looks through the media, and the moments found. Models, indexes and ranking live in
 * Rust; nothing here is part of the project, so there is nothing to undo.
 */
import { create } from "zustand";

import {
  commands,
  type ContentMatch,
  type ContentQuery,
  type ContentSearchStatus_Serialize,
  events,
  type IpcError,
  type JobId,
  type JobProgress_Deserialize,
  type JobStage,
  type MediaView_Serialize,
} from "@/bindings";
import { t } from "@/i18n";
import { errorToast, isIpcError, logError } from "@/ipc/errors";
import { waitForJob } from "@/ipc/jobResults";
import { run, useAppStore } from "@/stores/appStore";
import { previewMedia, seekSource } from "@/stores/playheadStore";
import { showToast } from "@/stores/toastStore";

export type ContentJob = {
  id: JobId;
  stage: JobStage;
  /** 0..=1, `null` until the first `job-progress`. */
  progress: number | null;
  cancelling: boolean;
};

export type ContentSearchState = {
  /** `null` until the first answer. */
  status: ContentSearchStatus_Serialize | null;
  job: ContentJob | null;
  /** Grows when a search may find more than before. */
  indexVersion: number;
  /**
   * The media (`mediaSignature`) the job was last started for. It is started by itself once for
   * each, so a cancelled or failed run stays stopped until the user continues it or adds media.
   */
  startedFor: string | null;
  /** The answer to `query`; kept while a newer search runs. */
  found: { query: ContentQuery; matches: ContentMatch[] } | null;
  searching: boolean;
};

const initialState: ContentSearchState = {
  status: null,
  job: null,
  indexVersion: 0,
  startedFor: null,
  found: null,
  searching: false,
};

export const useContentSearchStore = create<ContentSearchState>()(() => initialState);

/** While the job runs, finished media are taken into the shown answer this often at most. */
const REFRESH_MS = 3000;

let refreshTimer: ReturnType<typeof setTimeout> | undefined;
/** Counts the searches, so that only the newest one's answer is shown. */
let searches = 0;
let statusRequests = 0;

/** For tests. */
export function resetContentSearch(): void {
  clearTimeout(refreshTimer);
  refreshTimer = undefined;
  searches += 1;
  statusRequests += 1;
  useContentSearchStore.setState(initialState, true);
}

/** Changes when media is added, removed, relinked or found missing. */
export const mediaSignature = (media: readonly MediaView_Serialize[]): string =>
  media
    .filter((item) => item.kind !== "audio")
    .map((item) => `${item.id}:${item.previewVersion}:${item.status}`)
    .join("|");

/** Whether the job should start by itself for the media `signature`. */
export function shouldStartIndexing(
  s: Pick<ContentSearchState, "status" | "job" | "startedFor">,
  signature: string,
): boolean {
  return (
    s.status !== null &&
    s.status.downloaded &&
    s.status.pending > 0 &&
    s.job === null &&
    s.status.job === null &&
    s.startedFor !== signature
  );
}

/** Asks what can be searched now, and follows a job this window does not know yet. */
export async function refreshContentStatus(): Promise<void> {
  const request = ++statusRequests;
  let status: ContentSearchStatus_Serialize;
  try {
    status = await commands.getContentSearchStatus();
  } catch (error) {
    logError(error);
    return;
  }
  if (request !== statusRequests) return;
  useContentSearchStore.setState({ status });
  if (status.job !== null && useContentSearchStore.getState().job === null) follow(status.job);
}

function follow(id: JobId): void {
  const { status } = useContentSearchStore.getState();
  const stage = status?.downloaded === false ? "downloadingModel" : "indexingContent";
  useContentSearchStore.setState({ job: { id, stage, progress: null, cancelling: false } });
  void waitForJob(id).then(({ error }) => finishContentJob(id, error));
}

/** Looks through the media that cannot be searched yet; `allowDownload` after the user agreed. */
export async function startContentIndexing(signature: string, allowDownload: boolean): Promise<void> {
  if (useContentSearchStore.getState().job) return;
  useContentSearchStore.setState({ startedFor: signature });
  try {
    follow(await commands.startContentIndexing(allowDownload));
  } catch (error) {
    // Another window or an earlier start got there first.
    if (isIpcError(error) && error.kind === "busy") await refreshContentStatus();
    else {
      logError(error);
      showToast(errorToast(error, t.mediaBin.content.failed));
    }
  }
}

/** Stops the job. What was looked through stays, and the next run goes on there. */
export function cancelContentIndexing(): void {
  const { job } = useContentSearchStore.getState();
  if (!job || job.cancelling) return;
  useContentSearchStore.setState({ job: { ...job, cancelling: true } });
  void run(commands.cancelJob(job.id));
}

/** The end of the job: nothing to say after a cancel or a success, the status line shows it. */
export function finishContentJob(id: JobId, error: IpcError | null): void {
  if (useContentSearchStore.getState().job?.id !== id) return;
  useContentSearchStore.setState({ job: null });
  if (error && error.kind !== "cancelled") showToast(errorToast(error, t.mediaBin.content.failed));
  refreshNow();
}

function refreshNow(): void {
  clearTimeout(refreshTimer);
  refreshTimer = undefined;
  useContentSearchStore.setState((s) => ({ indexVersion: s.indexVersion + 1 }));
  void refreshContentStatus();
}

/** Fed by `startContentSearchSync`: progress of the running job (other jobs are ignored). */
export function contentJobProgress(event: JobProgress_Deserialize): void {
  const { job } = useContentSearchStore.getState();
  if (job?.id !== event.jobId) return;
  if (job.stage !== event.stage && event.stage === "indexingContent") void refreshContentStatus();
  useContentSearchStore.setState({ job: { ...job, stage: event.stage, progress: event.progress ?? null } });
}

/** Fed by `startContentSearchSync`: one more medium can be searched. */
export function contentIndexChanged(): void {
  refreshTimer ??= setTimeout(refreshNow, REFRESH_MS);
}

export async function searchContent(query: ContentQuery): Promise<void> {
  const search = ++searches;
  useContentSearchStore.setState({ searching: true });
  try {
    const matches = await commands.searchContent(query);
    if (search === searches) useContentSearchStore.setState({ found: { query, matches }, searching: false });
  } catch (error) {
    if (search !== searches) return;
    logError(error);
    useContentSearchStore.setState({ found: null, searching: false });
    showToast(errorToast(error, t.mediaBin.content.searchFailed));
  }
}

/** Forgets the answer, and the one still on its way. */
export function clearContentResults(): void {
  searches += 1;
  useContentSearchStore.setState({ found: null, searching: false });
}

/** Shows a found moment in the preview: the media alone, at the picture that fits best. */
export function openMoment(match: ContentMatch): void {
  previewMedia(match.media);
  seekSource(match.best);
}

export async function deleteContentModels(): Promise<void> {
  const done = await run(commands.deleteContentModels());
  if (done !== undefined) {
    clearContentResults();
    showToast({ tone: "info", text: t.mediaBin.content.modelDeleted });
  }
  await refreshContentStatus();
}

/** Feeds the events of the job into this state. Start it once from `App`; returns the cleanup. */
export function startContentSearchSync(): () => void {
  const subscriptions = [
    events.jobProgress.listen((e) => contentJobProgress(e.payload)),
    events.contentIndexChanged.listen(() => contentIndexChanged()),
  ];
  for (const subscription of subscriptions) subscription.catch(useAppStore.getState().reportError);
  return () => {
    clearTimeout(refreshTimer);
    refreshTimer = undefined;
    for (const subscription of subscriptions) {
      void subscription.then((stop) => stop()).catch(() => undefined);
    }
  };
}
