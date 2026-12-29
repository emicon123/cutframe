/**
 * Cutouts in the UI (F4.01, F4.02, task 0930; design `local-cutout.md` §7): whether each clip's
 * cutout is prepared (a mirror of Rust's `CutoutStates`), the one running job, the open download
 * question and the armed brush. UI state only: subject and marks are part of the project.
 */
import { create } from "zustand";

import type {
  ClipId,
  ClipView_Serialize,
  CutoutState,
  CutoutStates,
  CutoutSubject_Serialize,
  EffectInstanceView_Serialize,
  JobId,
  JobProgress_Deserialize,
  JobStage,
  PreviewCutoutTarget,
  ProjectView_Serialize,
  TrackedRegionView,
} from "@/bindings";
import { disarmEyedropper } from "@/features/compositing/eyedropper";
import { instanceOf } from "@/features/compositing/mask";
import type { InspectorItem } from "@/features/inspector/sections";
import type { Point } from "@/features/preview/manipulate";
import { disarmTracking } from "@/features/tracking/objectTracking";
import { playheadStore } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";

/** The background removal package (`effects/cutout`), at most one per clip. */
export const CUTOUT_ID = "cutout";
/** The most brush marks one clip keeps (Rust's `MAX_CUTOUT_MARKS`). */
export const MAX_CUTOUT_MARKS = 32;

const PEOPLE: CutoutSubject_Serialize = { kind: "people" };

export type CutoutJob = {
  id: JobId;
  stage: JobStage;
  /** 0..=1, `null` until the first `job-progress`. */
  progress: number | null;
  cancelling: boolean;
};

/** The question before the first download of a model. */
export type CutoutConsent = {
  /** What to prepare after a yes; empty: the whole project. */
  clips: ClipId[];
  /** The size of all models to download. */
  bytes: string;
};

export type CutoutBrush = { clip: ClipId; keep: boolean };

type CutoutStore = {
  /** Of the applied states; `null` before the first ones. */
  revision: number | null;
  /** Every clip with an enabled effect that reads its cutout. */
  states: ReadonlyMap<ClipId, CutoutState>;
  job: CutoutJob | null;
  consent: CutoutConsent | null;
  /** Keep or Remove is on: presses on the preview paint on this clip. */
  brush: CutoutBrush | null;
  /** The stroke being painted (source UV). */
  stroke: readonly Point[];
};

export const useCutoutStore = create<CutoutStore>()(() => ({
  revision: null,
  states: new Map(),
  job: null,
  consent: null,
  brush: null,
  stroke: [],
}));

/** Takes over the states from Rust, unless newer (or the same) ones were applied before. */
export function applyCutoutStates({ revision, clips }: CutoutStates): void {
  const applied = useCutoutStore.getState().revision;
  if (applied !== null && revision <= applied) return;
  useCutoutStore.setState({ revision, states: new Map(clips.map(({ clip, state }) => [clip, state])) });
}

/** Progress of the running job (other jobs are ignored). */
export function cutoutProgress({ jobId, stage, progress }: JobProgress_Deserialize): void {
  const { job } = useCutoutStore.getState();
  if (job?.id === jobId) useCutoutStore.setState({ job: { ...job, stage, progress: progress ?? null } });
}

// ── Clips ─────────────────────────────────────────────────────────────────────────────────────

/** A clip whose picture can be cut out: of a video or photo file, not of an animated sticker. */
export function canCutOut({ clip, media }: InspectorItem): boolean {
  if (clip.visual == null || !media || media.animated || media.kind === "audio") return false;
  return clip.source.kind === "freeze" || (clip.source.kind === "media" && clip.source.loopLen == null);
}

/** What the clip's cutout shows (people unless an object was chosen). */
export const subjectOf = (clip: Pick<ClipView_Serialize, "visual">): CutoutSubject_Serialize =>
  clip.visual?.cutout ?? PEOPLE;

/** The clip's background removal, or `null`. */
export const removalOf = (clip: Pick<ClipView_Serialize, "effects">): EffectInstanceView_Serialize | null =>
  instanceOf(clip, CUTOUT_ID);

/** The tracked objects a cutout of `item` can show; none on a photo. */
export function cutoutObjects(
  { clip, media }: InspectorItem,
  regions: readonly TrackedRegionView[],
): TrackedRegionView[] {
  if (media?.kind !== "video") return [];
  const own = new Set(clip.trackedRegions);
  // A freeze frame lists no objects of its own, but takes any of its video.
  const listed = (id: string) => clip.source.kind === "freeze" || own.has(id);
  const subject = subjectOf(clip);
  const chosen = subject.kind === "object" ? subject.region : null;
  return regions.filter(
    (r) => r.kind === "object" && r.media === media.id && (listed(r.id) || r.id === chosen),
  );
}

/** The regions some cutout of the open timeline shows: Rust refuses to delete them. */
export function regionsInUse(tracks: ProjectView_Serialize["tracks"]): ReadonlySet<string> {
  const used = tracks.flatMap((track) => track.clips.map(subjectOf));
  return new Set(used.flatMap((subject) => (subject.kind === "object" ? [subject.region] : [])));
}

// ── Brush ─────────────────────────────────────────────────────────────────────────────────────

/** Turns the brush on; the preview has one draw mode at a time. */
export function armBrush(clip: ClipId, keep: boolean): void {
  disarmTracking();
  disarmEyedropper();
  useCutoutStore.setState({ brush: { clip, keep }, stroke: [] });
}

export function disarmBrush(): void {
  const { brush, stroke } = useCutoutStore.getState();
  if (brush !== null || stroke.length > 0) useCutoutStore.setState({ brush: null, stroke: [] });
}

/** The armed clip and the time of the frame that is painted on, for the preview pointer. */
export function brushTarget(): { clip: ClipId; at: number } | null {
  const { brush } = useCutoutStore.getState();
  return brush && { clip: brush.clip, at: playheadStore.getState().time };
}

/** The stroke being painted; empty when it ends. */
export function setBrushStroke(stroke: readonly Point[]): void {
  useCutoutStore.setState({ stroke });
}

/** What `setPreviewOverlay` draws: the marks of the armed clip and the unfinished stroke. */
export function cutoutTarget({
  brush,
  stroke,
}: Pick<CutoutStore, "brush" | "stroke">): PreviewCutoutTarget | null {
  return brush && { clip: brush.clip, draft: [...stroke], keep: brush.keep };
}

/** Whether the armed clip still has an object to correct (an undo can take it away). */
export function brushStillFits(brush: CutoutBrush): boolean {
  for (const track of useProjectStore.getState().state?.project.tracks ?? [])
    for (const clip of track.clips)
      if (clip.id === brush.clip) return !track.locked && subjectOf(clip).kind === "object";
  return false;
}
