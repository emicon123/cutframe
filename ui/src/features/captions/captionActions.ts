/**
 * Caption commands as the UI runs them (design `captions.md` §2): transcription start, cancel and
 * result, subtitle import and export, split, merge, delete and batch styling. Every model change is
 * one Rust command (one history entry); failures become translated toasts.
 */
import {
  type ClipId,
  commands,
  type IpcError,
  type JobId,
  type JobProgress_Deserialize,
  type SubtitleFormat,
  type TextStyle,
  type TrackId,
  type TranscriptionReport_Deserialize,
  type TranscriptionSettings_Deserialize,
  type WordRef,
} from "@/bindings";
import { openPanel } from "@/features/editor/layout";
import { fileNameOf } from "@/features/media-bin/dropTarget";
import { t } from "@/i18n";
import { errorToast, isIpcError, logError } from "@/ipc/errors";
import { waitForJob } from "@/ipc/jobResults";
import { run } from "@/stores/appStore";
import { useProjectStore } from "@/stores/projectStore";
import { selectionStore, setSelection } from "@/stores/selectionStore";
import { showToast } from "@/stores/toastStore";
import { useUiStore } from "@/stores/uiStore";

import { mergeForSelection } from "./captions";
import {
  closeTranscriptionDialog,
  setCaptionMode,
  setCaptionTrack,
  setCaret,
  useCaptionStore,
} from "./captionStore";
import { presetStyle } from "./presets";
import type { SpeechScope } from "./speechScope";

// ── Transcription ─────────────────────────────────────────────────────────────────────────────

/** `transcriptionReport`s by job, kept until the job's `jobFinished` is handled. */
const reports = new Map<JobId, TranscriptionReport_Deserialize>();

/** Fed by `captionSync`: the report arrives just before the job's `jobFinished`. */
export function rememberReport(report: TranscriptionReport_Deserialize): void {
  reports.set(report.jobId, report);
}

/** Fed by `captionSync`: progress of the running transcription (other jobs are ignored). */
export function transcriptionProgress(event: JobProgress_Deserialize): void {
  const { job } = useCaptionStore.getState();
  if (job?.id !== event.jobId) return;
  useCaptionStore.setState({ job: { ...job, stage: event.stage, progress: event.progress ?? null } });
}

/**
 * Starts a transcription and follows it to its end. Resolves the immediate error (`busy`,
 * `invalidEdit`, `unavailable`) or `null` once the job runs; the result arrives as a toast.
 */
export async function startTranscription(settings: TranscriptionSettings_Deserialize): Promise<unknown> {
  let id: JobId;
  try {
    id = await commands.startTranscription(settings);
  } catch (error) {
    logError(error);
    return error;
  }
  useCaptionStore.setState({ job: { id, stage: null, progress: null, cancelling: false } });
  void waitForJob(id).then(({ error }) => finishTranscription(id, error));
  return null;
}

/** Cancels the running transcription; its `jobFinished` (`cancelled`) ends it. */
export function cancelTranscription(): void {
  const { job } = useCaptionStore.getState();
  if (!job || job.cancelling) return;
  useCaptionStore.setState({ job: { ...job, cancelling: true } });
  void run(commands.cancelJob(job.id));
}

/**
 * The end of a transcription: a toast with the number of captions, the captions panel on the new
 * track, or the translated failure. A cancel needs no toast: the user asked for it.
 */
export function finishTranscription(id: JobId, error: IpcError | null): void {
  const report = reports.get(id);
  reports.delete(id);
  if (useCaptionStore.getState().job?.id === id) useCaptionStore.setState({ job: null });
  const tt = t.captions.transcription;
  if (error) {
    if (error.kind !== "cancelled") showToast(errorToast(error, tt.failed));
    return;
  }
  const track = report?.track ?? null;
  if (!track || !report) {
    showToast({ tone: "info", text: tt.nothing });
    return;
  }
  showToast({ tone: "success", text: tt.done(report.captions) });
  closeTranscriptionDialog();
  showCaptionsPanel(track);
}

/** Opens the left panel on the Captions tab, showing `track` (as lines or as a transcript). */
export function showCaptionsPanel(track: TrackId | null): void {
  if (track) setCaptionTrack(track);
  if (useCaptionStore.getState().mode === "silences") setCaptionMode("lines");
  useUiStore.getState().setLeftTab("captions");
  openPanel("mediaBin");
}

/** The text of an immediate `startTranscription` failure, for the dialog. */
export function startErrorText(error: unknown): string {
  const tt = t.captions.transcription;
  if (!isIpcError(error)) return t.errors.unknown;
  if (error.kind === "busy") return tt.busy;
  if (error.kind === "unavailable") return tt.unavailable;
  if (error.kind === "invalidEdit") return tt.invalid;
  return t.errors.kinds[error.kind];
}

// ── Subtitle files ────────────────────────────────────────────────────────────────────────────

/** File → Import subtitles… (F3.05): one new caption track with the default preset. */
export async function importSubtitles(
  style: TextStyle = presetStyle("clean"),
  positionY: number | null = null,
): Promise<void> {
  try {
    const result = await commands.importSubtitlesDialog(t.captions.importFilter, style, positionY ?? 0.38);
    if (!result) return;
    showToast({
      tone: result.skipped > 0 ? "info" : "success",
      text: t.captions.imported(result.captions),
      detail: result.skipped > 0 ? t.captions.skipped(result.skipped) : undefined,
    });
    showCaptionsPanel(result.track);
  } catch (error) {
    logError(error);
    showToast(errorToast(error, t.captions.importFailed));
  }
}

/** File → Export subtitles… (F3.06): SRT or plain text through the save dialog. Not an edit. */
export async function exportSubtitles(track: TrackId, format: SubtitleFormat): Promise<void> {
  try {
    const path = await commands.exportSubtitlesDialog(track, format, t.captions.exportFilters[format]);
    if (path) showToast({ tone: "success", text: t.captions.exported(fileNameOf(path)) });
  } catch (error) {
    logError(error);
    showToast(errorToast(error, t.captions.exportFailed));
  }
}

// ── Lines ─────────────────────────────────────────────────────────────────────────────────────

/** Splits `clip` at UTF-8 byte `at` (`splitCaption`); the right half becomes the selection. */
export async function splitCaption(clip: ClipId, at: number): Promise<ClipId | undefined> {
  const right = await run(commands.splitCaption(clip, at));
  if (right) {
    setCaret(null);
    setSelection([right]);
  }
  return right;
}

/** Edit → Split caption at the cursor: the caret of the last focused caption field. */
export function splitAtCaret(): void {
  const { caret } = useCaptionStore.getState();
  if (caret) void splitCaption(caret.clip, caret.at);
}

/** Merges consecutive captions (`mergeCaptions`); the merged caption becomes the selection. */
export async function mergeCaptions(clips: readonly ClipId[]): Promise<void> {
  const merged = await run(commands.mergeCaptions([...clips]));
  if (merged) setSelection([merged]);
}

/** Ctrl+M, Edit → Merge captions: the selected captions, or the one selected with the next. */
export function mergeSelectedCaptions(): void {
  const tracks = useProjectStore.getState().state?.project.tracks ?? [];
  const targets = mergeForSelection(tracks, selectionStore.getState().clips);
  if (targets) void mergeCaptions(targets);
}

/** Deletes caption lines (`deleteClips`, no ripple: the other captions keep their times). */
export function deleteCaptions(clips: readonly ClipId[]): void {
  if (clips.length > 0) void run(commands.deleteClips([...clips], false));
}

/** Gives every listed caption the preset's whole style: one `setTextStyle` entry (F3.03). */
export function applyCaptionStyle(clips: readonly ClipId[], style: TextStyle): void {
  if (clips.length > 0) void run(commands.setTextStyle([...clips], { key: "style", value: style }, "commit"));
}

// ── Transcript ────────────────────────────────────────────────────────────────────────────────

/** Cuts `words` out of the video in one undo step (`cutWords`); `true` when it did. */
export async function cutWords(words: WordRef[], scope: SpeechScope, fillers: boolean): Promise<boolean> {
  if (words.length === 0) return false;
  return (await run(commands.cutWords(words, scope.track, scope.cutMain, fillers))) !== undefined;
}
