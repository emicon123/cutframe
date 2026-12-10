import { commands, type JobId, type MediaId } from "@/bindings";
import { t } from "@/i18n";
import { waitForJob } from "@/ipc/jobResults";
import { takeQueuedPaths } from "@/lib/dialogs";
import { run } from "@/stores/appStore";
import { isImportJob, useImportStore } from "@/stores/importStore";

function track(id: JobId | null | undefined): void {
  if (id) useImportStore.getState().dispatch({ type: "started", id });
}

/**
 * Opens the native file dialog (from Rust) and imports the chosen files. In an e2e build a queued
 * open answer stands in for the dialog (`lib/dialogs.ts`).
 */
export async function importFromDialog(): Promise<void> {
  const queued = takeQueuedPaths({ rustDialog: "importMediaDialog" });
  if (queued !== undefined) return importPaths(queued);
  track(await run(commands.importMediaDialog(t.mediaBin.filterLabel)));
}

/** Imports dropped files and folders; Rust decides what is importable. */
export async function importPaths(paths: string[]): Promise<void> {
  if (paths.length === 0) return;
  track(await run(commands.importMedia(paths)));
}

/**
 * Imports dropped paths like `importPaths` and resolves the ids of the media they stand for, in
 * order: added files and files that were already imported. Empty when nothing was importable.
 */
export async function importPathsForPlacement(paths: string[]): Promise<MediaId[]> {
  if (paths.length === 0) return [];
  return importJobForPlacement(await run(commands.importMedia(paths)));
}

/**
 * Tracks an already started import job and resolves the media it stands for, in order: added files
 * and files that were already imported. Empty without a job or when it failed.
 */
export async function importJobForPlacement(id: JobId | null | undefined): Promise<MediaId[]> {
  if (!id) return [];
  track(id);
  const { files, error } = await waitForJob(id);
  if (error) return [];
  return files.flatMap(({ outcome }) =>
    outcome.kind === "added" || outcome.kind === "alreadyImported" ? [outcome.media] : [],
  );
}

export function cancelImport(id: JobId): void {
  useImportStore.getState().dispatch({ type: "cancelRequested", id });
  void run(commands.cancelJob(id));
}

/** Cancels every running import (Esc in the media panel). Returns whether there was one. */
export function cancelAllImports(): boolean {
  const imports = useImportStore.getState().jobs.filter(isImportJob);
  for (const job of imports) if (!job.cancelling) cancelImport(job.id);
  return imports.length > 0;
}

/** Removes media from the project (one undo step). Resolves whether it succeeded. */
export async function removeMedia(ids: readonly MediaId[]): Promise<boolean> {
  if (ids.length === 0) return false;
  return (await run(commands.removeMedia([...ids]))) !== undefined;
}

/** Opens Explorer with the media file selected. */
export function revealMedia(id: MediaId): void {
  void run(commands.revealMedia(id));
}
