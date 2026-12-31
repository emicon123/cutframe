/**
 * The *Captions* tab of the left panel: a switch between the caption lines (F3.02; design
 * `captions.md` §2) and the speech tools that cut the video (design `speech-tools.md` §2), with
 * auto captions, import and export in the header.
 */
import { Captions, ChevronDown, Download, Sparkles, Upload } from "lucide-react";
import { type ReactNode, useState } from "react";

import type { SubtitleFormat } from "@/bindings";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { usePreviewOccluder } from "@/features/preview/occlusion";
import { t } from "@/i18n";
import { cn } from "@/lib/utils";
import { useProjectStore } from "@/stores/projectStore";

import { exportSubtitles, importSubtitles } from "./captionActions";
import { CaptionLines } from "./CaptionLines";
import { captionTracks, pickTrack } from "./captions";
import { type CaptionMode, openTranscriptionDialog, setCaptionMode, useCaptionStore } from "./captionStore";
import { SilencesView } from "./SilencesView";
import { TranscriptView } from "./TranscriptView";

const SUBTITLE_FORMATS: readonly SubtitleFormat[] = ["srt", "txt"];
const MODES: readonly CaptionMode[] = ["lines", "transcript", "silences"];

export function CaptionsPanel({ tabs }: { tabs?: ReactNode }) {
  const tracks = useProjectStore((s) => s.state?.project.tracks);
  const rate = useProjectStore((s) => s.state?.project.settings.frameRate);
  const preferred = useCaptionStore((s) => s.track);
  const mode = useCaptionStore((s) => s.mode);
  const track = tracks ? pickTrack(tracks, preferred) : null;
  const captions = tracks ? captionTracks(tracks) : [];

  return (
    <section
      className="flex h-full flex-col bg-panel"
      aria-label={t.captions.title}
      // Delete and Ctrl+M act on the caption rows here, not on the timeline selection.
      data-shortcut-scope="captions"
    >
      {/* The buttons wrap below the tabs in a narrow panel (longer tab names in Polish). */}
      <header className="flex min-h-9 shrink-0 flex-wrap items-center justify-between gap-x-1 border-b px-2 py-0.5">
        {tabs ?? <h2 className="font-semibold">{t.captions.title}</h2>}
        <div className="flex items-center gap-0.5">
          <Button
            variant="ghost"
            size="icon-sm"
            aria-label={t.captions.autoCaptions}
            title={t.captions.autoCaptionsTip}
            disabled={!tracks}
            onClick={() => openTranscriptionDialog()}
          >
            <Sparkles className="size-4" aria-hidden />
          </Button>
          <Button
            variant="ghost"
            size="icon-sm"
            aria-label={t.captions.import}
            title={t.captions.importTip}
            disabled={!tracks}
            onClick={() => void importSubtitles()}
          >
            <Upload className="size-4" aria-hidden />
          </Button>
          <ExportMenu track={track?.id ?? null} />
        </div>
      </header>
      <ModeSwitch mode={mode} />
      {mode === "transcript" && tracks ? (
        <TranscriptView tracks={captions} />
      ) : mode === "silences" && tracks ? (
        <SilencesView />
      ) : track && rate ? (
        <CaptionLines track={track} tracks={captions} rate={rate} />
      ) : (
        <EmptyState disabled={!tracks} />
      )}
    </section>
  );
}

/** *Lines | Transcript | Silences* (design `speech-tools.md` §2). */
function ModeSwitch({ mode }: { mode: CaptionMode }) {
  return (
    <div role="group" aria-label={t.captions.modes.label} className="flex shrink-0 gap-1 border-b px-3 py-2">
      {MODES.map((each) => (
        <Button
          key={each}
          size="xs"
          variant="ghost"
          className={cn("min-w-0 flex-1", mode === each && "active-soft")}
          aria-pressed={mode === each}
          data-testid={`captions-mode-${each}`}
          onClick={() => setCaptionMode(each)}
        >
          <span className="truncate">{t.captions.modes[each]}</span>
        </Button>
      ))}
    </div>
  );
}

function ExportMenu({ track }: { track: string | null }) {
  const [open, setOpen] = useState(false);
  usePreviewOccluder(open);
  return (
    <DropdownMenu open={open} onOpenChange={setOpen}>
      <DropdownMenuTrigger asChild>
        <Button
          variant="ghost"
          size="sm"
          className="px-1.5"
          aria-label={t.captions.export}
          title={t.captions.exportTip}
          disabled={track === null}
        >
          <Download className="size-4" aria-hidden />
          <ChevronDown className="size-3" aria-hidden />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        {SUBTITLE_FORMATS.map((format) => (
          <DropdownMenuItem key={format} onSelect={() => track && void exportSubtitles(track, format)}>
            {t.captions.exportFormats[format]}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function EmptyState({ disabled }: { disabled: boolean }) {
  return (
    <div className="flex flex-1 flex-col items-center justify-center gap-2 p-6 text-center text-muted-foreground">
      <Captions className="size-8 opacity-60" aria-hidden />
      <p className="font-medium text-foreground">{t.captions.empty}</p>
      <p className="text-xs">{t.captions.emptyHint}</p>
      <div className="mt-2 flex flex-wrap justify-center gap-2">
        <Button size="sm" disabled={disabled} onClick={() => openTranscriptionDialog()}>
          <Sparkles aria-hidden />
          {t.captions.autoCaptions}
        </Button>
        <Button size="sm" variant="outline" disabled={disabled} onClick={() => void importSubtitles()}>
          <Upload aria-hidden />
          {t.captions.import}
        </Button>
      </div>
    </div>
  );
}
