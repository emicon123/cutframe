import { useEffect } from "react";

import { TooltipProvider } from "@/components/ui/tooltip";
import { AboutDialog } from "@/features/about/AboutDialog";
import { startLoudnessSync } from "@/features/audio/loudness";
import { startSoundJobSync } from "@/features/audio/soundJobs";
import { startMeterSync } from "@/features/audio/meters";
import { listenToAudioSync } from "@/features/audio-sync/audioSync";
import { startAutoSync } from "@/features/auto/autoSync";
import { startBeatSync } from "@/features/beats/beatSync";
import { startFramingSync } from "@/features/framing/framingSync";
import { startCaptionSync } from "@/features/captions/captionSync";
import { TranscriptionDialog } from "@/features/captions/TranscriptionDialog";
import { startCutoutSync } from "@/features/cutout/cutoutActions";
import { startFaceSync } from "@/features/retouch/retouchActions";
import { CutoutConsentDialog } from "@/features/cutout/CutoutConsentDialog";
import { startFaceBlurSync } from "@/features/effects/faceBlur";
import { EditorLayout } from "@/features/editor/EditorLayout";
import { installShortcuts } from "@/features/editor/shortcuts";
import { ShortcutsDialog } from "@/features/editor/ShortcutsDialog";
import { ExportDialog } from "@/features/export/ExportDialog";
import { QuitExportDialog } from "@/features/export/QuitExportDialog";
import { HomeScreen } from "@/features/home/HomeScreen";
import { ErrorDialog } from "@/features/notifications/ErrorDialog";
import { Toaster } from "@/features/notifications/Toaster";
import { PreferencesDialog } from "@/features/preferences/PreferencesDialog";
import { loadPreferences } from "@/features/preferences/preferencesStore";
import { startContentSearchSync } from "@/features/media-bin/contentSearch";
import { startPreviewSync } from "@/features/preview/overlaySync";
import { syncPreviewSettings } from "@/features/preview/previewStore";
import { startArchiveSync } from "@/features/project/archive";
import { ProjectSettingsDialog } from "@/features/project/ProjectSettingsDialog";
import { RecoveryDialog } from "@/features/project/RecoveryDialog";
import { UnsavedChangesDialog } from "@/features/project/UnsavedChangesDialog";
import { VersionsDialog } from "@/features/project/VersionsDialog";
import { useWindowTitle } from "@/features/project/useWindowTitle";
import { startRemovalSync } from "@/features/removal/objectRemoval";
import { startUpscaleSync } from "@/features/upscale/upscale";
import { startObjectTrackingSync } from "@/features/tracking/objectTracking";
import { checkOnStartup, startUpdateSync } from "@/features/updater/updater";
import { startVoiceoverSync } from "@/features/voiceover/voiceoverStore";
import { startExportSync } from "@/ipc/exportSync";
import { startJobListSync } from "@/ipc/jobListSync";
import { startJobSync } from "@/ipc/jobSync";
import { startProjectSync } from "@/ipc/projectSync";
import { startProxySync } from "@/ipc/proxySync";
import { startRenderCacheSync } from "@/ipc/renderCacheSync";
import { useUiStore } from "@/stores/uiStore";

export function App() {
  useEffect(() => startJobSync(), []);
  useEffect(() => startJobListSync(), []);
  useEffect(() => startProxySync(), []);
  useEffect(() => startRenderCacheSync(), []);
  useEffect(() => startExportSync(), []);
  useEffect(() => startCaptionSync(), []);
  useEffect(() => startBeatSync(), []);
  useEffect(() => startAutoSync(), []);
  useEffect(() => listenToAudioSync(), []);
  useEffect(() => startFramingSync(), []);
  useEffect(() => startArchiveSync(), []);
  useEffect(() => startFaceBlurSync(), []);
  useEffect(() => startObjectTrackingSync(), []);
  useEffect(() => startRemovalSync(), []);
  useEffect(() => startUpscaleSync(), []);
  useEffect(() => startCutoutSync(), []);
  useEffect(() => startFaceSync(), []);
  useEffect(() => startContentSearchSync(), []);
  useEffect(() => startMeterSync(), []);
  useEffect(() => startLoudnessSync(), []);
  useEffect(() => startSoundJobSync(), []);
  useEffect(() => startVoiceoverSync(), []);
  useEffect(() => startProjectSync(), []);
  useEffect(() => installShortcuts(), []);
  useEffect(() => void loadPreferences(), []);
  // The preview quality preference and the view: Rust does not keep them (render-graph.md §8).
  useEffect(() => syncPreviewSettings(), []);
  // The selection overlay and the layout of the paused frame (preview-manipulation.md §6).
  useEffect(() => startPreviewSync(), []);
  useEffect(() => startUpdateSync(), []);
  useWindowTitle();
  const settingsOpen = useUiStore((s) => s.projectSettingsOpen);
  const setSettingsOpen = useUiStore((s) => s.setProjectSettingsOpen);
  const view = useUiStore((s) => s.view);
  // Nothing until startup has opened the launch path, so it does not flash the home screen.
  const started = useUiStore((s) => s.started);
  // After the first screen is up, never in its way; a failure only reaches the console (F0.12).
  useEffect(() => {
    if (started) checkOnStartup();
  }, [started]);

  return (
    <TooltipProvider delayDuration={400}>
      {/* Home unmounts the editor, and with it the native preview (`setPreviewVisible(false)`). */}
      {view === "editor" ? <EditorLayout /> : started && <HomeScreen />}
      <ProjectSettingsDialog open={settingsOpen} onOpenChange={setSettingsOpen} />
      <VersionsDialog />
      {/* Before ShortcutsDialog, which Preferences → Shortcuts opens on top of it. */}
      <PreferencesDialog />
      <ShortcutsDialog />
      <ExportDialog />
      <TranscriptionDialog />
      <CutoutConsentDialog />
      <RecoveryDialog />
      {/* Before the unsaved prompt: quitting asks about the export first. */}
      <QuitExportDialog />
      <UnsavedChangesDialog />
      <AboutDialog />
      {/* After the unsaved prompt: a failed save from it shows on top. */}
      <ErrorDialog />
      <Toaster />
    </TooltipProvider>
  );
}
