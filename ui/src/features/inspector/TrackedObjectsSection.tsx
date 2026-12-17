/**
 * Inspector → Effects → Tracked objects (F3.38, task 0766; design `region-tracking.md` §2, §7):
 * "Track object" arms the draw mode on the preview; while the clip's tracking job runs, its
 * progress and Cancel. Below, the tracked objects of the clip's media inside its used part: a
 * click selects one (its box is drawn on the paused preview), a double-click renames it, and each
 * row can blur or delete its object.
 */
import { Trash2 } from "lucide-react";
import { useRef, useState } from "react";
import { useStore } from "zustand";
import { useShallow } from "zustand/react/shallow";

import type { TrackedRegionView } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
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
import {
  blurTrackedObject,
  removeTrackedObject,
  renameTrackedObject,
} from "@/features/tracking/trackingActions";
import { t } from "@/i18n";
import { cn } from "@/lib/utils";
import { playheadStore } from "@/stores/playheadStore";

import { useLookCatalog } from "./lookFields";
import type { InspectorItem } from "./sections";

const tt = t.inspector.tracking;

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
  if (!canTrackObjects(item)) return null;
  const byId = new Map(regions.map((region) => [region.id, region]));
  const rows = clip.trackedRegions.flatMap((id) => byId.get(id) ?? []);
  const running = job?.clip === clip.id ? job : null;
  const armed = drawing?.clip === clip.id;
  const reason = trackDisabledReason(item, job, playheadOver);
  const strength = strengthRange(effects).default;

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
  onSelect,
  onBlur,
}: {
  region: TrackedRegionView;
  selected: boolean;
  locked: boolean;
  onSelect: () => void;
  onBlur: () => void;
}) {
  const [editing, setEditing] = useState(false);
  // Enter / Escape end the edit; the blur that may follow must not end it a second time.
  const ended = useRef(false);
  const label = regionLabel(region);
  const edit = () => {
    ended.current = false;
    setEditing(true);
  };
  const finish = (value: string | null) => {
    if (ended.current) return;
    ended.current = true;
    setEditing(false);
    if (value !== null) renameTrackedObject(region.id, value, region.name ?? null);
  };
  return (
    <li
      className={cn("flex items-center gap-1 rounded-sm px-1", selected && "bg-accent")}
      data-testid={`tracked-object-row-${region.id}`}
      data-selected={selected}
    >
      {editing ? (
        <Input
          autoFocus
          aria-label={tt.renameLabel(label)}
          className="h-6 flex-1 px-1.5 text-xs md:text-xs"
          defaultValue={region.name ?? ""}
          placeholder={tt.defaultNames[region.kind](region.number)}
          maxLength={100}
          data-testid="tracked-object-name-input"
          onKeyDown={(event) => {
            if (event.key === "Enter") finish(event.currentTarget.value);
            if (event.key === "Escape") {
              // Only the edit ends: not the draw mode, the selection or full screen.
              event.stopPropagation();
              finish(null);
            }
          }}
          onBlur={(event) => finish(event.currentTarget.value)}
        />
      ) : (
        <button
          type="button"
          className="min-w-0 flex-1 truncate rounded-sm py-0.5 text-left text-xs focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
          title={tt.renameHint}
          aria-pressed={selected}
          data-testid="tracked-object-name"
          onClick={onSelect}
          onDoubleClick={edit}
          onKeyDown={(event) => {
            if (event.key === "F2") edit();
          }}
        >
          {label}
        </button>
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
      <Button
        size="icon-xs"
        variant="ghost"
        aria-label={tt.removeLabel(label)}
        title={tt.removeLabel(label)}
        data-testid="tracked-object-delete"
        onClick={() => removeTrackedObject(region.id)}
      >
        <Trash2 aria-hidden />
      </Button>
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
