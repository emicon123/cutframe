/**
 * Render preview / Delete rendered preview of the timeline menu (design `performance.md` §4.5).
 * Not undo steps: rendered parts are cached files, not part of the project.
 */
import { commands, type JobId } from "@/bindings";
import { t } from "@/i18n";
import { reportJobFailure } from "@/ipc/jobFailure";
import { run } from "@/stores/appStore";

/** Jobs whose end is waited for: asking again while one runs returns the same job. */
const awaited = new Set<JobId>();

/** Only a job asked for here reports a failure as a toast; automatic ones fail quietly. */
export async function renderPreview(): Promise<void> {
  const id = await run(commands.renderPreviewCache());
  if (id === undefined || awaited.has(id)) return;
  awaited.add(id);
  await reportJobFailure(id, t.timeline.renderPreviewFailed);
  awaited.delete(id);
}

export async function clearPreview(): Promise<void> {
  await run(commands.clearPreviewCache());
}
