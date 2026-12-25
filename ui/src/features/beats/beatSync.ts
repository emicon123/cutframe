import { events } from "@/bindings";
import { useAppStore } from "@/stores/appStore";

import { beatProgress, rememberBeatReport } from "./beatStore";

/**
 * Feeds the events of the beat detection into its state: `jobProgress` and the report (before
 * `jobFinished`, which `jobResults` delivers). Start it before a job can start. Returns a cleanup
 * function.
 */
export function startBeatSync(): () => void {
  const subscriptions = [
    events.jobProgress.listen((e) => beatProgress(e.payload)),
    events.beatDetectionReport.listen((e) => rememberBeatReport(e.payload)),
  ];
  for (const subscription of subscriptions) {
    subscription.catch(useAppStore.getState().reportError);
  }
  return () => {
    for (const subscription of subscriptions) {
      void subscription.then((stop) => stop()).catch(() => undefined);
    }
  };
}
