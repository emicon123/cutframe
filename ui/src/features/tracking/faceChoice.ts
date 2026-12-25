/**
 * Choosing which found faces to blur (task 0775, design `region-tracking.md` §14): the ticked
 * faces, and the numbered boxes over the paused preview. UI state only: the faces are tracked
 * regions of kind `face` in the project, the blurs ordinary `privacy-blur` instances.
 */
import { create } from "zustand";

import type {
  ClipId,
  ClipView_Serialize,
  PreviewFacesTarget,
  TrackedRegionId,
  TrackedRegionView,
  TrackView_Serialize,
} from "@/bindings";
import { t } from "@/i18n";
import type { Point } from "@/features/preview/manipulate";
import { showToast } from "@/stores/toastStore";

import { blurRegions } from "./trackingActions";

/** Most regions one blur command takes (`app_core::tracking::MAX_BLURRED_REGIONS`). */
export const MAX_BLURRED_REGIONS = 8;

type FaceChoiceState = {
  /** The clip whose face list is open in the inspector: only then its boxes are drawn. */
  listed: ClipId | null;
  /** The boxes over the preview are on. */
  boxes: boolean;
  chosen: ReadonlySet<TrackedRegionId>;
};

export const useFaceChoiceStore = create<FaceChoiceState>()(() => ({
  listed: null,
  boxes: true,
  chosen: new Set(),
}));

/** The face list of `clip` opened; returns what to call when it closes. */
export function listFaces(clip: ClipId): () => void {
  useFaceChoiceStore.setState({ listed: clip });
  return () => {
    if (useFaceChoiceStore.getState().listed === clip) useFaceChoiceStore.setState({ listed: null });
  };
}

export function setFaceBoxes(boxes: boolean): void {
  useFaceChoiceStore.setState({ boxes });
}

export function toggleFace(region: TrackedRegionId): void {
  const chosen = new Set(useFaceChoiceStore.getState().chosen);
  if (!chosen.delete(region)) chosen.add(region);
  useFaceChoiceStore.setState({ chosen });
}

/** Ticks or unticks all of `regions`; other clips' faces keep their ticks. */
export function chooseFaces(regions: readonly TrackedRegionId[], on: boolean): void {
  const chosen = new Set(useFaceChoiceStore.getState().chosen);
  for (const region of regions) {
    if (on) chosen.add(region);
    else chosen.delete(region);
  }
  useFaceChoiceStore.setState({ chosen });
}

/** The found faces seen in `clip`, in the project's order. */
export function facesOf(
  clip: Pick<ClipView_Serialize, "trackedRegions">,
  regions: readonly TrackedRegionView[],
): TrackedRegionView[] {
  const own = new Set(clip.trackedRegions);
  return regions.filter((region) => region.kind === "face" && own.has(region.id));
}

/** Whether a blur made from `region` is on in `clip`. */
export function isBlurred(clip: Pick<ClipView_Serialize, "effects">, region: TrackedRegionId): boolean {
  return clip.effects.some((effect) => effect.region === region && effect.enabled);
}

/** Blurs `faces` in `clip` (one undo step) and unticks them. */
export async function blurChosen(
  clip: ClipId,
  faces: readonly TrackedRegionId[],
  defaultStrength: number,
): Promise<void> {
  const tf = t.inspector.faceBlur;
  if (!(await blurRegions(clip, faces, defaultStrength, tf.failed))) return;
  chooseFaces(faces, false);
  showToast({ tone: "success", text: tf.blurred(faces.length) });
}

/** The face boxes of `setPreviewOverlay`: the listed clip's, while it is selected. */
export function facesTarget(
  state: Pick<FaceChoiceState, "listed" | "boxes" | "chosen">,
  tracks: readonly TrackView_Serialize[],
  regions: readonly TrackedRegionView[],
  selection: readonly ClipId[],
): PreviewFacesTarget | null {
  const { listed, boxes, chosen } = state;
  if (!boxes || listed === null || !selection.includes(listed)) return null;
  const clip = tracks.flatMap((track) => track.clips).find((c) => c.id === listed);
  const faces = clip ? facesOf(clip, regions) : [];
  if (faces.length === 0) return null;
  return { clip: listed, faces: faces.map(({ id }) => ({ region: id, chosen: chosen.has(id) })) };
}

/** A face box on screen (`PreviewLayout.faces`), finite numbers only. */
export type ScreenFace = { region: TrackedRegionId; corners: readonly [Point, Point, Point, Point] };

/** Twice the area of a quad. */
function area(corners: readonly Point[]): number {
  const sum = corners.reduce((total, a, i) => {
    const b = corners[(i + 1) % corners.length] ?? a;
    return total + a.x * b.y - a.y * b.x;
  }, 0);
  return Math.abs(sum);
}

/** The smallest of `faces` whose box holds `p` (`inside` tests one), or `null`. */
export function hitFace(
  faces: readonly ScreenFace[],
  inside: (corners: readonly Point[]) => boolean,
): TrackedRegionId | null {
  const hit = faces.filter((face) => inside(face.corners)).sort((a, b) => area(a.corners) - area(b.corners));
  return hit[0]?.region ?? null;
}
