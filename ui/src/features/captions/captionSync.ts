import { events } from "@/bindings";
import { useAppStore } from "@/stores/appStore";
import { useProjectStore } from "@/stores/projectStore";

import { rememberReport, transcriptionProgress } from "./captionActions";
import { rememberSpeechReport, speechProgress } from "./readAloud";
import { forgetSilences, rememberSilenceReport, silenceProgress } from "./silenceStore";

/**
 * Feeds the events of the speech jobs into their state: `jobProgress` of the running
 * transcription, silence analysis and text to speech, and their reports (before `jobFinished`, which `jobResults`
 * delivers to whoever started the job). Start it before a job can start. Returns a cleanup
 * function.
 */
export function startCaptionSync(): () => void {
  const subscriptions = [
    events.jobProgress.listen((e) => {
      transcriptionProgress(e.payload);
      silenceProgress(e.payload);
      speechProgress(e.payload);
    }),
    events.transcriptionReport.listen((e) => rememberReport(e.payload)),
    events.silenceAnalysisReport.listen((e) => rememberSilenceReport(e.payload)),
    events.textToSpeechReport.listen((e) => rememberSpeechReport(e.payload)),
  ];
  for (const subscription of subscriptions) {
    subscription.catch(useAppStore.getState().reportError);
  }
  const stopProject = useProjectStore.subscribe((s, previous) => {
    if (s.state?.project.id !== previous.state?.project.id) forgetSilences();
  });
  return () => {
    stopProject();
    for (const subscription of subscriptions) {
      void subscription.then((stop) => stop()).catch(() => undefined);
    }
  };
}
