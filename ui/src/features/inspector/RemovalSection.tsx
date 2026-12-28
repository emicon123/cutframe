/**
 * Inspector → Effects → Remove object (F4.03, design `object-removal.md` §7): takes a tracked object of
 * the clip out of its video and fills its place with the background. Below, the objects removed so
 * far: the eye shows one again or hides it without a new run.
 */
import { Eraser, Eye, EyeOff } from "lucide-react";
import { useEffect, useId, useRef, useState } from "react";

import type { ClipRemovalView_Serialize, TrackedRegionView } from "@/bindings";
import { Button } from "@/components/ui/button";
import { NativeSelect } from "@/components/ui/native-select";
import { InlineJobProgress } from "@/features/jobs/InlineJobProgress";
import {
  AREA_NAMES,
  cancelRemoval,
  removalDisabledReason,
  type RemovalArea,
  removalLabel,
  removeObject,
  showRemoval,
  useRemovalStore,
} from "@/features/removal/objectRemoval";
import { canTrackObjects, useTrackingStore } from "@/features/tracking/objectTracking";
import { regionLabel } from "@/features/tracking/regionName";
import { t } from "@/i18n";
import { useUiStore } from "@/stores/uiStore";

import type { InspectorItem } from "./sections";

const tr = t.inspector.removal;

export function RemovalSection({
  item,
  regions,
}: {
  item: InspectorItem;
  regions: readonly TrackedRegionView[];
}) {
  const ids = { object: useId(), area: useId() };
  const { job, area } = useRemovalStore();
  const tracked = useTrackingStore((s) => s.selected);
  const [picked, setPicked] = useState<string | null>(null);
  const requested = useUiStore((s) => s.removalRequested);
  const root = useRef<HTMLDivElement>(null);

  // "Remove object…" in the clip menu brings the section into view.
  useEffect(() => {
    if (!requested) return;
    root.current?.scrollIntoView({ block: "center" });
    useUiStore.getState().setRemovalRequested(false);
  }, [requested]);

  if (!canTrackObjects(item)) return null;
  const { clip } = item;
  const inside = new Set(clip.trackedRegions);
  const objects = regions.filter((region) => inside.has(region.id));
  const known = (id: string | null | undefined) => objects.find((object) => object.id === id)?.id;
  // Until one is picked here: the object selected in the list above, else the newest.
  const object = known(picked) ?? known(tracked?.region) ?? objects.at(-1)?.id;
  const reason = removalDisabledReason(item, job);

  return (
    <div ref={root} className="flex flex-col gap-2 rounded-md border p-2" data-testid="removal-section">
      <span className="text-xs font-medium">{tr.title}</span>
      {job?.clip === clip.id ? (
        <InlineJobProgress
          label={tr.running}
          progress={job.progress}
          cancelling={job.cancelling}
          onCancel={cancelRemoval}
          testId="removal-progress"
        />
      ) : object === undefined ? (
        <p className="text-2xs text-muted-foreground" data-testid="removal-hint">
          {tr.trackFirst}
        </p>
      ) : (
        <>
          <div className="grid grid-cols-[5rem_1fr] items-center gap-2 text-xs">
            <label htmlFor={ids.object} className="text-muted-foreground">
              {tr.object}
            </label>
            <NativeSelect
              id={ids.object}
              className="h-7 min-w-0 px-2 text-xs"
              value={object}
              data-testid="removal-object"
              onChange={(event) => setPicked(event.target.value)}
            >
              {objects.map((each) => (
                <option key={each.id} value={each.id}>
                  {regionLabel(each)}
                </option>
              ))}
            </NativeSelect>
            <label htmlFor={ids.area} className="text-muted-foreground">
              {tr.area}
            </label>
            <NativeSelect
              id={ids.area}
              className="h-7 min-w-0 px-2 text-xs"
              value={area}
              data-testid="removal-area"
              onChange={(event) => useRemovalStore.setState({ area: event.target.value as RemovalArea })}
            >
              {AREA_NAMES.map((name) => (
                <option key={name} value={name}>
                  {tr.areas[name]}
                </option>
              ))}
            </NativeSelect>
          </div>
          <Button
            size="xs"
            variant="outline"
            disabled={reason !== null}
            data-testid="removal-button"
            onClick={() => void removeObject(clip.id, object)}
          >
            <Eraser aria-hidden />
            {tr.button}
          </Button>
          <p className="text-2xs text-muted-foreground" data-testid="removal-hint">
            {reason ?? tr.hint}
          </p>
        </>
      )}
      {clip.removals.length > 0 && (
        <ul className="flex flex-col gap-1" aria-label={tr.list}>
          {clip.removals.map((removal) => (
            <RemovedRow
              key={removal.id}
              removal={removal}
              locked={item.track.locked}
              onToggle={() => showRemoval(clip.id, removal, !removal.shown)}
            />
          ))}
        </ul>
      )}
    </div>
  );
}

function RemovedRow({
  removal,
  locked,
  onToggle,
}: {
  removal: ClipRemovalView_Serialize;
  locked: boolean;
  onToggle: () => void;
}) {
  const label = removalLabel(removal);
  const action = removal.shown ? tr.restore(label) : tr.hide(label);
  return (
    <li className="flex flex-col px-1" data-testid="removed-object">
      <div className="flex items-center gap-1">
        <span className="min-w-0 flex-1 truncate text-xs">{label}</span>
        <span className="text-2xs text-muted-foreground">{removal.shown ? tr.removed : tr.visible}</span>
        <Button
          size="icon-xs"
          variant="ghost"
          aria-label={action}
          title={action}
          disabled={locked}
          data-testid="removed-object-toggle"
          onClick={onToggle}
        >
          {removal.shown ? <EyeOff aria-hidden /> : <Eye aria-hidden />}
        </Button>
      </div>
      {removal.shown && !removal.complete && (
        <p className="text-2xs text-destructive" data-testid="removed-object-incomplete">
          {tr.incomplete}
        </p>
      )}
    </li>
  );
}
