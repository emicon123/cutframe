/**
 * The name of a tracked object or a found face in its list (tasks 0766, 0775): a click acts on the
 * row, a double-click or F2 renames it.
 */
import { useRef, useState } from "react";

import type { TrackedRegionView } from "@/bindings";
import { Input } from "@/components/ui/input";
import { regionLabel } from "@/features/tracking/regionName";
import { renameTrackedObject } from "@/features/tracking/trackingActions";
import { t } from "@/i18n";

const tt = t.inspector.tracking;

export function RegionName({
  region,
  pressed,
  onClick,
}: {
  region: TrackedRegionView;
  pressed: boolean;
  onClick: () => void;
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
  if (editing) {
    return (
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
    );
  }
  return (
    <button
      type="button"
      className="min-w-0 flex-1 truncate rounded-sm py-0.5 text-left text-xs focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
      title={tt.renameHint}
      aria-pressed={pressed}
      data-testid="tracked-object-name"
      onClick={onClick}
      onDoubleClick={edit}
      onKeyDown={(event) => {
        if (event.key === "F2") edit();
      }}
    >
      {label}
    </button>
  );
}
