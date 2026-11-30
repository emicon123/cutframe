/**
 * UI state of captions (design `captions.md` §2, §6): the auto captions dialog, the running
 * transcription as the dialog and the status bar show it, the caption track the panel shows, the
 * inspector's *Apply to all captions* switch and the caret of the last focused caption field. Not
 * part of the model: the captions themselves arrive through `project-changed`.
 */
import { create } from "zustand";

import type { ClipId, JobId, JobStage, TrackId } from "@/bindings";

export type TranscriptionJob = {
  id: JobId;
  /** `null` until the first `job-progress`. */
  stage: JobStage | null;
  /** 0..=1, `null` while unknown. */
  progress: number | null;
  cancelling: boolean;
};

/** Where *Split caption at the cursor* splits: a caption field's caret, in UTF-8 bytes. */
export type CaptionCaret = { clip: ClipId; at: number };

type CaptionStore = {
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
  dialogOpen: false,
  job: null,
  track: null,
  applyToAll: true,
  caret: null,
}));

export function openTranscriptionDialog(): void {
  useCaptionStore.setState({ dialogOpen: true });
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
