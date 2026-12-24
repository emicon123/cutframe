/**
 * *Read aloud* (F3.09; design `speech-tools.md` §2, §5): the voices installed in the operating
 * system, the picked voice and rate (kept for the session) and the running job, which Rust turns
 * into audio clips on a new track in one undo step.
 */
import { create } from "zustand";

import {
  type ClipId,
  commands,
  type IpcError,
  type JobId,
  type JobProgress_Deserialize,
  type TextToSpeechReport,
  type VoiceInfo,
} from "@/bindings";
import { locale, t } from "@/i18n";
import { errorToast, isIpcError, logError } from "@/ipc/errors";
import { waitForJob } from "@/ipc/jobResults";
import { run } from "@/stores/appStore";
import { showToast, type ToastInput } from "@/stores/toastStore";

export type SpeechJob = {
  id: JobId;
  /** 0..=1, `null` until the first `job-progress`. */
  progress: number | null;
  cancelling: boolean;
};

type ReadAloudState = {
  job: SpeechJob | null;
  /** The installed voices, those of the UI language first; `null` until the first answer. */
  voices: readonly VoiceInfo[] | null;
  /** The voice the user picked; `null` uses the first one. */
  voice: string | null;
  rate: number;
};

export const useReadAloudStore = create<ReadAloudState>()(() => ({
  job: null,
  voices: null,
  voice: null,
  rate: 1,
}));

/** Rust accepts these rates (`tts.rs`). */
export const RATE_RANGE = { min: 0.5, max: 2 } as const;

// ── Voices ────────────────────────────────────────────────────────────────────────────────────

const speaks = (voice: VoiceInfo, language: string) =>
  voice.language.toLowerCase().split(/[-_]/)[0] === language;

/** Voices of `language` first, the rest by language, keeping the system's order otherwise. */
export function sortVoices(voices: readonly VoiceInfo[], language: string): VoiceInfo[] {
  return [...voices].sort(
    (a, b) =>
      Number(speaks(b, language)) - Number(speaks(a, language)) || a.language.localeCompare(b.language),
  );
}

/** The voice in use: the picked one while it is installed, else the first; `null` without voices. */
export function chosenVoice(s: Pick<ReadAloudState, "voices" | "voice">): VoiceInfo | null {
  return s.voices?.find((each) => each.id === s.voice) ?? s.voices?.[0] ?? null;
}

/** Asks the system for its voices; the user may have just installed one. */
export async function loadVoices(): Promise<void> {
  try {
    useReadAloudStore.setState({ voices: sortVoices(await commands.listVoices(), locale) });
  } catch (error) {
    logError(error);
    useReadAloudStore.setState({ voices: [] });
  }
}

export const setVoice = (voice: string): void => useReadAloudStore.setState({ voice });
export const setRate = (rate: number): void => useReadAloudStore.setState({ rate });

// ── Job ───────────────────────────────────────────────────────────────────────────────────────

/** `textToSpeechReport`s by job, kept until the job's `jobFinished` is handled. */
const reports = new Map<JobId, TextToSpeechReport>();

/** Fed by `captionSync`: the report arrives just before the job's `jobFinished`. */
export function rememberSpeechReport(report: TextToSpeechReport): void {
  reports.set(report.jobId, report);
}

/** Fed by `captionSync`: progress of the running job (other jobs are ignored). */
export function speechProgress(event: JobProgress_Deserialize): void {
  const { job } = useReadAloudStore.getState();
  if (job?.id !== event.jobId) return;
  useReadAloudStore.setState({ job: { ...job, progress: event.progress ?? null } });
}

function startErrorText(error: unknown): string {
  const tr = t.inspector.readAloud;
  if (!isIpcError(error)) return t.errors.unknown;
  if (error.kind === "invalidEdit") return tr.invalid;
  if (error.kind === "unavailable") return tr.voiceGone;
  return t.errors.kinds[error.kind];
}

/** Reads the texts of `clips` with the chosen voice; an immediate failure becomes a toast. */
export async function startReadAloud(clips: ClipId[]): Promise<void> {
  const state = useReadAloudStore.getState();
  const voice = chosenVoice(state);
  if (state.job || !voice) return;
  let id: JobId;
  try {
    id = await commands.startTextToSpeech(clips, voice.id, state.rate);
  } catch (error) {
    logError(error);
    showToast({ tone: "error", text: t.inspector.readAloud.failed, detail: startErrorText(error) });
    // The voice may have been removed: show what is installed now.
    void loadVoices();
    return;
  }
  useReadAloudStore.setState({ job: { id, progress: null, cancelling: false } });
  void waitForJob(id).then(({ error }) => finishReadAloud(id, error));
}

/** Cancels the running job; its `jobFinished` (`cancelled`) ends it without a toast. */
export function cancelReadAloud(): void {
  const { job } = useReadAloudStore.getState();
  if (!job || job.cancelling) return;
  useReadAloudStore.setState({ job: { ...job, cancelling: true } });
  void run(commands.cancelJob(job.id));
}

/** What was added, and what the user may want to fix. */
export function speechToast(report: TextToSpeechReport): ToastInput {
  const tr = t.inspector.readAloud;
  const notes = [
    report.overlapping > 0 ? tr.overlapping(report.overlapping) : null,
    report.skipped > 0 ? tr.skipped(report.skipped) : null,
  ].filter((note) => note !== null);
  return {
    tone: report.overlapping > 0 ? "info" : "success",
    text: tr.added(report.clips.length),
    detail: notes.length > 0 ? notes.join(" ") : undefined,
  };
}

/** The end of a job: the report's toast, nothing after a cancel, else the failure. */
export function finishReadAloud(id: JobId, error: IpcError | null): void {
  const report = reports.get(id);
  reports.delete(id);
  if (useReadAloudStore.getState().job?.id === id) useReadAloudStore.setState({ job: null });
  if (error) {
    if (error.kind !== "cancelled") showToast(errorToast(error, t.inspector.readAloud.failed));
    return;
  }
  if (report) showToast(speechToast(report));
}
