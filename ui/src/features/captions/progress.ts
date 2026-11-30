/** What the auto captions dialog and the status bar show for a running transcription. Pure. */
import type { SpeechModelInfo } from "@/bindings";
import { formatBytes } from "@/features/preferences/preferences";
import { jobStageText, t } from "@/i18n";

import type { TranscriptionJob } from "./captionStore";

export type JobView = {
  /** The stage, translated ("Downloading the speech model"); "Starting…" before the first event. */
  stage: string;
  /** 0..=100, `null` while unknown. */
  percent: number | null;
  /** The download as "120.0 MB of 547.4 MB", else `null`. */
  detail: string | null;
};

export function jobView(job: TranscriptionJob, model: SpeechModelInfo | null): JobView {
  const tt = t.captions.transcription;
  if (job.stage === null) return { stage: tt.starting, percent: null, detail: null };
  const percent = job.progress === null ? null : Math.round(Math.min(1, Math.max(0, job.progress)) * 100);
  let detail: string | null = null;
  if (job.stage === "downloadingModel" && job.progress !== null && model) {
    const total = Number(model.bytes);
    if (Number.isFinite(total) && total > 0) {
      const done = String(Math.floor(total * Math.min(1, Math.max(0, job.progress))));
      detail = tt.downloadOf(formatBytes(done), formatBytes(model.bytes));
    }
  }
  return { stage: jobStageText(job.stage), percent, detail };
}

/** The status bar line, e.g. "Auto captions: Transcribing 42%". */
export function statusText(job: TranscriptionJob): string {
  const view = jobView(job, null);
  const tt = t.captions.transcription;
  return view.percent === null ? tt.status(view.stage) : tt.statusPercent(view.stage, view.percent);
}

/** The model select's option text, e.g. "Accurate · 547.4 MB · downloaded". */
export function modelOptionText(info: SpeechModelInfo): string {
  const tt = t.captions.transcription;
  const state = info.downloaded
    ? tt.downloaded
    : info.partialBytes
      ? tt.partial(formatBytes(info.partialBytes))
      : tt.notDownloaded;
  return tt.modelOption(tt.models[info.model], formatBytes(info.bytes), state);
}
