/**
 * UI state of captions (design `captions.md` §2, §6): the auto captions dialog, the running
 * transcription as the dialog and the status bar show it, the caption track the panel shows, the
 * inspector's *Apply to all captions* switch and the caret of the last focused caption field. Not
 * part of the model: the captions themselves arrive through `project-changed`.
 */
import { create } from "zustand";

import type { ClipId, FillerLanguage, JobId, JobStage, TrackId } from "@/bindings";
import { locale } from "@/i18n";

export type TranscriptionJob = {
  id: JobId;
  /** `null` until the first `job-progress`. */
  stage: JobStage | null;
  /** 0..=1, `null` while unknown. */
  progress: number | null;
  cancelling: boolean;
};

/** What the captions panel shows: the caption lines or one of the speech tools. */
export type CaptionMode = "lines" | "transcript" | "silences";

/** Where *Split caption at the cursor* splits: a caption field's caret, in UTF-8 bytes. */
export type CaptionCaret = { clip: ClipId; at: number };

type CaptionStore = {
  /** What *Keep filler words* starts with in the auto captions dialog opened now. */
  keepFillers: boolean;
  /** The language the filler words are looked for in. */
  fillerLanguage: FillerLanguage;
  mode: CaptionMode;
  /** The track the speech tools cut along; `null` or a gone one takes Rust's default. */
  speechTrack: TrackId | null;
  /** *Also cut the picture*, where the speech track leaves a choice. */
  cutMain: boolean;
  dialogOpen: boolean;
  job: TranscriptionJob | null;
  /** The caption track the panel shows; `null` picks the topmost one. */
  track: TrackId | null;
  /** Inspector: style edits on a caption go to every caption of its track (on by default). */
  applyToAll: boolean;
  /** The caret of the focused caption field, `null` when none is focused or it cannot split. */
  caret: CaptionCaret | null;
};

export const useCaptionStore = create<CaptionStore>()(() => ({
  keepFillers: false,
  fillerLanguage: locale,
  mode: "lines",
  speechTrack: null,
  cutMain: true,
  dialogOpen: false,
  job: null,
  track: null,
  applyToAll: true,
  caret: null,
}));

export function setCaptionMode(mode: CaptionMode): void {
  useCaptionStore.setState({ mode });
}

export function setFillerLanguage(fillerLanguage: FillerLanguage): void {
  useCaptionStore.setState({ fillerLanguage });
}

export function setSpeechTrack(speechTrack: TrackId): void {
  useCaptionStore.setState({ speechTrack });
}

export function setCutMain(cutMain: boolean): void {
  useCaptionStore.setState({ cutMain });
}

/** `keepFillers`: opened to edit by the transcript, where filler words should show. */
export function openTranscriptionDialog({ keepFillers = false }: { keepFillers?: boolean } = {}): void {
  useCaptionStore.setState({ dialogOpen: true, keepFillers });
}

export function closeTranscriptionDialog(): void {
  useCaptionStore.setState({ dialogOpen: false });
}

export function setCaptionTrack(track: TrackId | null): void {
  useCaptionStore.setState({ track });
}

export function setApplyToAll(applyToAll: boolean): void {
  useCaptionStore.setState({ applyToAll });
}

export function setCaret(caret: CaptionCaret | null): void {
  const current = useCaptionStore.getState().caret;
  if (current?.clip === caret?.clip && current?.at === caret?.at) return;
  useCaptionStore.setState({ caret });
}
