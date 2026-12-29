/**
 * Inspector → Effects → Tracked objects (F3.38, task 0766; design `region-tracking.md` §2, §7):
 * "Track object" arms the draw mode on the preview; while the clip's tracking job runs, its
 * progress and Cancel. Below, the tracked objects of the clip's media inside its used part: a
 * click selects one (its box is drawn on the paused preview), a double-click renames it, and each
 * row can cut out, blur or delete its object.
 */
import { Trash2 } from "lucide-react";
import { useStore } from "zustand";
import { useShallow } from "zustand/react/shallow";

import type { TrackedRegionView } from "@/bindings";
import { Button } from "@/components/ui/button";
import { cutOutObject } from "@/features/cutout/cutoutActions";
import { canCutOut, regionsInUse } from "@/features/cutout/cutoutStore";
import { strengthRange } from "@/features/effects/faceBlur";
import {
  armTracking,
  canTrackObjects,
  cancelTracking,
  disarmTracking,
  playheadInside,
  selectTrackedRegion,
  trackDisabledReason,
  type TrackingJob,
  useTrackingStore,
} from "@/features/tracking/objectTracking";
import { regionLabel } from "@/features/tracking/regionName";
import { blurTrackedObject, removeTrackedObject } from "@/features/tracking/trackingActions";
import { t } from "@/i18n";
import { cn } from "@/lib/utils";
import { playheadStore } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";

import { useLookCatalog } from "./lookFields";
import { RegionName } from "./RegionName";
import type { InspectorItem } from "./sections";

const tt = t.inspector.tracking;
const tc = t.inspector.cutout;

export function TrackedObjectsSection({
  item,
  regions,
}: {
  item: InspectorItem;
  regions: readonly TrackedRegionView[];
}) {
  const { drawing, job, selected } = useTrackingStore(
    useShallow((s) => ({ drawing: s.drawing, job: s.job, selected: s.selected })),
  );
  const { clip } = item;
  // Re-renders only when the playhead enters or leaves the clip.
  const playheadOver = useStore(playheadStore, (s) => playheadInside(clip, s.time));
  const { effects } = useLookCatalog();
  const tracks = useProjectStore((s) => s.state?.project.tracks);
  if (!canTrackObjects(item)) return null;
  const byId = new Map(regions.map((region) => [region.id, region]));
  // Faces have their own list, under Blur faces.
  const rows = clip.trackedRegions.flatMap((id) => byId.get(id) ?? []).filter((r) => r.kind === "object");
  const running = job?.clip === clip.id ? job : null;
  const armed = drawing?.clip === clip.id;
  const reason = trackDisabledReason(item, job, playheadOver);
  const strength = strengthRange(effects).default;
  const inUse = regionsInUse(tracks ?? []);

  return (
    <div className="flex flex-col gap-2 rounded-md border p-2" data-testid="tracked-objects-section">
      <span className="text-xs font-medium">{tt.title}</span>
      {running ? (
        <TrackingProgress job={running} />
      ) : armed ? (
        <div className="flex items-center gap-2">
          <p className="min-w-0 flex-1 text-xs" data-testid="track-object-hint">
            {tt.drawHint}
          </p>
          <Button size="xs" variant="outline" data-testid="track-object-cancel-draw" onClick={disarmTracking}>
            {tt.cancelDraw}
          </Button>
        </div>
      ) : (
        <>
          {/* A disabled button gets no pointer events, so the reason sits on a wrapper. */}
          <span title={reason ?? tt.buttonHint} className="flex">
            <Button
              size="xs"
              variant="outline"
              className="flex-1"
              disabled={reason !== null}
              data-testid="track-object-button"
              onClick={() => armTracking(clip.id)}
            >
              {tt.button}
            </Button>
          </span>
          {reason && <p className="text-2xs text-muted-foreground">{reason}</p>}
        </>
      )}
      {rows.length === 0 ? (
        <p className="text-2xs text-muted-foreground">{tt.empty}</p>
      ) : (
        <ul className="flex flex-col gap-1" aria-label={tt.list}>
          {rows.map((region) => (
            <TrackedObjectRow
              key={region.id}
              region={region}
              selected={selected?.clip === clip.id && selected.region === region.id}
              locked={item.track.locked}
              inUse={inUse.has(region.id)}
              onCutOut={canCutOut(item) ? () => void cutOutObject(clip.id, region.id) : null}
              onSelect={() => selectTrackedRegion({ clip: clip.id, region: region.id })}
              onBlur={() => blurTrackedObject(clip.id, region.id, strength)}
            />
          ))}
        </ul>
      )}
    </div>
  );
}

function TrackedObjectRow({
  region,
  selected,
  locked,
  inUse,
  onCutOut,
  onSelect,
  onBlur,
}: {
  region: TrackedRegionView;
  selected: boolean;
  locked: boolean;
  /** A cutout shows it: it cannot be deleted. */
  inUse: boolean;
  /** `null`: this clip cannot be cut out. */
  onCutOut: (() => void) | null;
  onSelect: () => void;
  onBlur: () => void;
}) {
  const label = regionLabel(region);
  return (
    <li
      className={cn("flex items-center gap-1 rounded-sm px-1", selected && "bg-accent")}
      data-testid={`tracked-object-row-${region.id}`}
      data-selected={selected}
    >
      <RegionName region={region} pressed={selected} onClick={onSelect} />
      {onCutOut && (
        <Button
          size="xs"
          variant="outline"
          aria-label={tc.cutOutLabel(label)}
          title={tc.cutOutLabel(label)}
          disabled={locked}
          data-testid="tracked-object-cut-out"
          onClick={onCutOut}
        >
          {tc.cutOut}
        </Button>
      )}
      <Button
        size="xs"
        variant="outline"
        aria-label={tt.blurLabel(label)}
        title={tt.blurLabel(label)}
        disabled={locked}
        data-testid="tracked-object-blur"
        onClick={onBlur}
      >
        {tt.blur}
      </Button>
      {/* A disabled button gets no pointer events, so the reason sits on a wrapper. */}
      <span title={inUse ? tc.regionInUse : tt.removeLabel(label)}>
        <Button
          size="icon-xs"
          variant="ghost"
          aria-label={tt.removeLabel(label)}
          disabled={inUse}
          data-testid="tracked-object-delete"
          onClick={() => removeTrackedObject(region.id)}
        >
          <Trash2 aria-hidden />
        </Button>
      </span>
    </li>
  );
}

function TrackingProgress({ job }: { job: TrackingJob }) {
  const percent = job.progress === null ? null : Math.round(Math.min(1, Math.max(0, job.progress)) * 100);
  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex items-baseline justify-between gap-2 text-xs">
        <span>{tt.progress}</span>
        <span className="text-muted-foreground tabular-nums">
          {percent === null ? "" : tt.percent(percent)}
        </span>
      </div>
      <div
        role="progressbar"
        aria-label={tt.progressLabel}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={percent ?? undefined}
        className="h-1.5 overflow-hidden rounded-full bg-muted"
        data-testid="track-object-progress"
      >
        <div
          className={cn("h-full bg-primary transition-[width]", percent === null && "w-1/3 animate-pulse")}
          style={percent === null ? undefined : { width: `${percent}%` }}
        />
      </div>
      <div>
        <Button
          size="xs"
          variant="outline"
          disabled={job.cancelling}
          data-testid="track-object-cancel"
          onClick={cancelTracking}
        >
          {job.cancelling ? tt.cancelling : tt.cancel}
        </Button>
      </div>
    </div>
  );
}
