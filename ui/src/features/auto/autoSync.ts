import { events } from "@/bindings";
import { useAppStore } from "@/stores/appStore";
import { useProjectStore } from "@/stores/projectStore";

import { autoEditProgress, forgetAutoEdit } from "./autoEditStore";
import { forgetHighlights, highlightProgress, rememberHighlightsAdded } from "./highlightStore";

/**
 * Feeds the events of the highlight and auto edit jobs into their stores: `jobProgress` and
 * `highlightsAddedReport` (before `jobFinished`, which `jobResults` delivers). Another project clears
 * both. Start it before a job can start. Returns a cleanup function.
 */
export function startAutoSync(): () => void {
  const subscriptions = [
    events.jobProgress.listen((e) => {
      highlightProgress(e.payload);
      autoEditProgress(e.payload);
    }),
    events.highlightsAddedReport.listen((e) => rememberHighlightsAdded(e.payload)),
  ];
  for (const subscription of subscriptions) {
    subscription.catch(useAppStore.getState().reportError);
  }
  const stopProject = useProjectStore.subscribe((s, previous) => {
    if (s.state?.project.id === previous.state?.project.id) return;
    forgetHighlights();
    forgetAutoEdit();
  });
  return () => {
    stopProject();
    for (const subscription of subscriptions) {
      void subscription.then((stop) => stop()).catch(() => undefined);
    }
  };
}
