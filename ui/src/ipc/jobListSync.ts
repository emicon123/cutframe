import { commands, events } from "@/bindings";
import { useAppStore } from "@/stores/appStore";
import { useJobStore } from "@/stores/jobStore";

/**
 * Keeps the job store in step with Rust's job list. It subscribes to `jobs-changed` and
 * `job-progress` first and only then fetches the list, so no change is missed in between; the
 * store drops whichever of the two lists is older. Returns a cleanup function.
 */
export function startJobListSync(): () => void {
  let disposed = false;
  const { applyList, applyProgress } = useJobStore.getState();
  const { reportError } = useAppStore.getState();
  const subscriptions = [
    events.jobsChanged.listen((e) => applyList(e.payload)),
    events.jobProgress.listen((e) => applyProgress(e.payload)),
  ];
  void Promise.all(subscriptions)
    .then(async () => {
      if (disposed) return;
      const list = await commands.listJobs();
      applyList(list);
    })
    .catch(reportError);
  return () => {
    disposed = true;
    for (const subscription of subscriptions) {
      void subscription.then((stop) => stop()).catch(() => undefined);
    }
  };
}
