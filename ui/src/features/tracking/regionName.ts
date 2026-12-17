/** The name a tracked region shows (task 0766): its own, or "Object {n}" / "Face {n}". */
import type { TrackedRegionView } from "@/bindings";
import { t } from "@/i18n";

export function regionLabel(view: Pick<TrackedRegionView, "kind" | "number" | "name">): string {
  const name = view.name?.trim();
  return name ? name : t.inspector.tracking.defaultNames[view.kind](view.number);
}
