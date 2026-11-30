import { events } from "@/bindings";
import { useAppStore } from "@/stores/appStore";

import { rememberReport, transcriptionProgress } from "./captionActions";

/**
 * Feeds the transcription events into the captions state: `jobProgress` of the running
 * transcription and its `transcriptionReport` (before `jobFinished`, which `jobResults` delivers
 * to `startTranscription`). Start it before a transcription can start. Returns a cleanup function.
 */
export function startCaptionSync(): () => void {
  const subscriptions = [
    events.jobProgress.listen((e) => transcriptionProgress(e.payload)),
    events.transcriptionReport.listen((e) => rememberReport(e.payload)),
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
