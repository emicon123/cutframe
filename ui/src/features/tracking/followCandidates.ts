/**
 * What another clip can follow (task 0766, design `region-tracking.md` §2.2 "Follow object"): the
 * tracked regions of the video clips on other video tracks that overlap the follower in time.
 * Pure; Rust bakes the keyframes (`followTrackedRegion`) and checks everything again.
 */
import type {
  ClipId,
  ClipView_Serialize,
  TrackedRegionId,
  TrackedRegionView,
  TrackView_Serialize,
} from "@/bindings";

import { regionLabel } from "./regionName";

export type FollowCandidate = {
  source: ClipId;
  region: TrackedRegionId;
  /** "Object 1 · clip name". */
  label: string;
};

type Span = Pick<ClipView_Serialize, "start" | "duration">;

const overlaps = (a: Span, b: Span) => a.start < b.start + b.duration && b.start < a.start + a.duration;

/** The `(source clip, region)` pairs `follower` can follow, in track and clip order. */
export function followCandidates(
  tracks: readonly TrackView_Serialize[],
  regions: readonly TrackedRegionView[],
  follower: ClipId,
  format: (object: string, clip: string) => string,
): FollowCandidate[] {
  const followerTrack = tracks.find((track) => track.clips.some((clip) => clip.id === follower));
  const clip = followerTrack?.clips.find((c) => c.id === follower);
  if (!followerTrack || !clip?.visual) return [];
  const byId = new Map(regions.map((region) => [region.id, region]));
  return tracks
    .filter((track) => track.id !== followerTrack.id && track.kind === "video")
    .flatMap((track) =>
      track.clips
        .filter((source) => source.id !== follower && overlaps(source, clip))
        .flatMap((source) =>
          source.trackedRegions.flatMap((id) => {
            const view = byId.get(id);
            return view
              ? [{ source: source.id, region: id, label: format(regionLabel(view), source.name) }]
              : [];
          }),
        ),
    );
}

/** The `<select>` value of a candidate, and back. */
export const candidateKey = (c: Pick<FollowCandidate, "source" | "region">) => `${c.source}|${c.region}`;
