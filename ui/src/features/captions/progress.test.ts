import { describe, expect, it } from "vitest";

import { formatBytes } from "@/features/preferences/preferences";
import { t } from "@/i18n";

import { jobView, modelOptionText, statusText } from "./progress";

const tt = t.captions.transcription;
const job = (stage: Parameters<typeof jobView>[0]["stage"], progress: number | null = null) => ({
  id: "j",
  stage,
  progress,
  cancelling: false,
});
const accurate = { model: "accurate" as const, bytes: "1048576000", downloaded: false, partialBytes: null };

describe("jobView", () => {
  it("says Starting before the first progress event", () => {
    expect(jobView(job(null), null)).toEqual({ stage: tt.starting, percent: null, detail: null });
  });

  it("names each stage and rounds the percentage", () => {
    expect(jobView(job("extractingAudio", 0.333), null)).toEqual({
      stage: t.mediaBin.job.stages.extractingAudio,
      percent: 33,
      detail: null,
    });
    expect(jobView(job("transcribing", 1.2), null).percent).toBe(100);
  });

  it("shows the download in bytes of the model size", () => {
    const view = jobView(job("downloadingModel", 0.5), accurate);
    expect(view.detail).toBe(tt.downloadOf(formatBytes("524288000"), formatBytes("1048576000")));
  });

  it("words the status bar line", () => {
    expect(statusText(job("transcribing", 0.42))).toBe(
      tt.statusPercent(t.mediaBin.job.stages.transcribing, 42),
    );
    expect(statusText(job("downloadingModel"))).toBe(tt.status(t.mediaBin.job.stages.downloadingModel));
  });
});

describe("modelOptionText", () => {
  it("shows name, size and whether the model is on this computer", () => {
    const size = formatBytes(accurate.bytes);
    expect(modelOptionText(accurate)).toBe(tt.modelOption(tt.models.accurate, size, tt.notDownloaded));
    expect(modelOptionText({ ...accurate, downloaded: true })).toBe(
      tt.modelOption(tt.models.accurate, size, tt.downloaded),
    );
    expect(modelOptionText({ ...accurate, partialBytes: "1024" })).toBe(
      tt.modelOption(tt.models.accurate, size, tt.partial(formatBytes("1024"))),
    );
  });
});
