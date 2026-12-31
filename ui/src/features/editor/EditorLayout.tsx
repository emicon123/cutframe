import { useEffect } from "react";
import { type PanelSize, useDefaultLayout } from "react-resizable-panels";

import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "@/components/ui/resizable";
import { Inspector } from "@/features/inspector/Inspector";
import { PreviewArea } from "@/features/preview/PreviewArea";
import { exitFullScreen, setPreviewCompare } from "@/features/preview/previewStore";
import { Timeline } from "@/features/timeline/Timeline";
import { VoiceoverPanel } from "@/features/voiceover/VoiceoverPanel";
import { closeVoiceover } from "@/features/voiceover/voiceoverStore";
import { type PanelKey, useUiStore } from "@/stores/uiStore";

import { Backdrop } from "./Backdrop";
import { HistoryPanel } from "./HistoryPanel";
import { LeftPanel } from "./LeftPanel";
import { LAYOUT_IDS, layoutStorage, PANEL_REFS } from "./layout";
import { StatusBar } from "./StatusBar";
import { TopBar } from "./TopBar";

/** A collapsed panel has its `collapsedSize` (0); open ones never go below their `minSize`. */
const COLLAPSED_BELOW_PERCENT = 0.5;

function trackCollapsed(panel: PanelKey) {
  return (size: PanelSize) =>
    useUiStore.getState().setPanelCollapsed(panel, size.asPercentage < COLLAPSED_BELOW_PERCENT);
}

const onMediaBinResize = trackCollapsed("mediaBin");
const onInspectorResize = trackCollapsed("inspector");

export function EditorLayout() {
  // Reset panel layout bumps the version: the groups remount and read the (now empty) storage.
  const layoutVersion = useUiStore((s) => s.layoutVersion);
  // Leaving the editor (Home) leaves full screen too: the window must not stay full screen
  // without a preview in it.
  useEffect(() => exitFullScreen, []);
  // Closing the project (Home) turns the before/after split off (F2.37).
  useEffect(() => () => setPreviewCompare(false), []);
  // Leaving the editor closes the Voiceover panel and the microphone (F2.78).
  useEffect(() => closeVoiceover, []);
  // While a voiceover take runs, only the Voiceover panel takes input (audio-basics.md §6.4).
  const recording = useUiStore((s) => s.recording);
  return (
    // Floating panels over the still app ground (task 1340): 8px round the editor and between panels.
    <div className="relative isolate flex h-full flex-col gap-2 app-ground p-2" data-testid="editor">
      <Backdrop />
      <div className="contents" inert={recording}>
        <TopBar />
      </div>
      <PanelGroups key={layoutVersion} recording={recording} />
      <StatusBar />
    </div>
  );
}

/**
 * Media bin, inspector and timeline collapse when dragged past their minimum size; sizes and
 * collapsed state are kept in `localStorage` (design `preferences.md` §6).
 */
function PanelGroups({ recording }: { recording: boolean }) {
  const historyPanelOpen = useUiStore((s) => s.historyPanelOpen);
  const voiceoverOpen = useUiStore((s) => s.voiceoverOpen);
  const rows = useDefaultLayout({ id: LAYOUT_IDS.rows, storage: layoutStorage });
  const columns = useDefaultLayout({ id: LAYOUT_IDS.columns, storage: layoutStorage });

  return (
    <ResizablePanelGroup
      orientation="vertical"
      className="min-h-0 flex-1"
      defaultLayout={rows.defaultLayout}
      onLayoutChanged={rows.onLayoutChanged}
    >
      <ResizablePanel id="panel-top" defaultSize="62%" minSize="30%">
        <ResizablePanelGroup
          orientation="horizontal"
          defaultLayout={columns.defaultLayout}
          onLayoutChanged={columns.onLayoutChanged}
        >
          <ResizablePanel
            id="panel-media-bin"
            defaultSize="20%"
            minSize="14%"
            maxSize="40%"
            collapsible
            panelRef={PANEL_REFS.mediaBin}
            onResize={onMediaBinResize}
          >
            <div className="h-full panel-card" inert={recording}>
              <LeftPanel />
            </div>
          </ResizablePanel>
          <ResizableHandle />
          <ResizablePanel id="panel-preview" defaultSize="61%" minSize="30%">
            <div className="h-full panel-card">
              <PreviewArea />
            </div>
          </ResizablePanel>
          <ResizableHandle />
          <ResizablePanel
            id="panel-inspector"
            defaultSize="19%"
            minSize="14%"
            maxSize="40%"
            collapsible
            panelRef={PANEL_REFS.inspector}
            onResize={onInspectorResize}
          >
            {/* Beside the preview, never over it: no preview occluder needed. */}
            <div className="flex h-full flex-col panel-card">
              <div className="min-h-0 flex-1">{voiceoverOpen ? <VoiceoverPanel /> : <Inspector />}</div>
              {historyPanelOpen && !voiceoverOpen && (
                <div className="flex h-2/5 min-h-32 flex-col">
                  <HistoryPanel />
                </div>
              )}
            </div>
          </ResizablePanel>
        </ResizablePanelGroup>
      </ResizablePanel>
      <ResizableHandle />
      <ResizablePanel id="panel-timeline" defaultSize="38%" minSize="20%" collapsible>
        <div className="h-full panel-card" inert={recording}>
          <Timeline />
        </div>
      </ResizablePanel>
    </ResizablePanelGroup>
  );
}
