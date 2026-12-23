import type { JobId } from "@/bindings";
import { showToast } from "@/stores/toastStore";

import { errorToast, logError } from "./errors";
import { waitForJob } from "./jobResults";

/**
 * For a job the user asked for: waits for its end and says why it failed, under `title`. A
 * cancelled one says nothing.
 */
export async function reportJobFailure(id: JobId, title: string): Promise<void> {
  const { error } = await waitForJob(id);
  if (!error || error.kind === "cancelled") return;
  logError(error);
  showToast(errorToast(error, title));
}
