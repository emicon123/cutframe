import { events } from "@/bindings";
import { useAppStore } from "@/stores/appStore";

import { framingProgress, rememberFramingReport } from "./framingStore";

/**
 * Feeds the events of the framing jobs into their state: `jobProgress` and the reports (before
 * `jobFinished`, which `jobResults` delivers). Start it before a job can start. Returns a cleanup
 * function.
 */
export function startFramingSync(): () => void {
  const subscriptions = [
    events.jobProgress.listen((e) => framingProgress(e.payload)),
    events.sceneDetectionReport.listen((e) =>
      rememberFramingReport({ kind: "sceneCuts", report: e.payload }),
    ),
    events.stabilizationReport.listen((e) => rememberFramingReport({ kind: "stabilize", report: e.payload })),
    events.autoReframeReport.listen((e) => rememberFramingReport({ kind: "reframe", report: e.payload })),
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
