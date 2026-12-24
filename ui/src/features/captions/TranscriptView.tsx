/**
 * The *Transcript* mode of the captions panel (F3.10; design `speech-tools.md` §2, §7): the words
 * of a caption track as flowing text. A click seeks, a drag, Shift+click or Shift+arrows select a
 * run, Delete cuts it out of the video as one undo step. While playing, the spoken word is marked.
 */
import { FileText, Scissors, Sparkles } from "lucide-react";
import { type KeyboardEvent, memo, type PointerEvent, useId, useMemo, useRef, useState } from "react";
import { useStore } from "zustand";

import type { TrackView_Serialize } from "@/bindings";
import { Button } from "@/components/ui/button";
import { t } from "@/i18n";
import { cn } from "@/lib/utils";
import { playheadStore, seekTo } from "@/stores/playheadStore";

import { cutWords } from "./captionActions";
import { openTranscriptionDialog, useCaptionStore } from "./captionStore";
import { CaptionTrackSelect } from "./CaptionTrackSelect";
import { FillerList } from "./FillerList";
import { useSpeechScope } from "./speechScope";
import { SpeechScopeFields } from "./SpeechScopeFields";
import {
  buildTranscript,
  extendSelection,
  pickTranscriptTrack,
  selectedRefs,
  selectionBounds,
  type Transcript,
  type TranscriptLine,
  wordAt,
  type WordSelection,
} from "./transcript";

const tt = t.captions.transcript;

export function TranscriptView({ tracks }: { tracks: readonly TrackView_Serialize[] }) {
  const preferred = useCaptionStore((s) => s.track);
  const track = pickTranscriptTrack(tracks, preferred);
  const transcript = useMemo(() => (track ? buildTranscript(track) : null), [track]);
  if (!track || !transcript || transcript.words.length === 0) {
    return (
      <div className="flex min-h-0 flex-1 flex-col">
        {track && tracks.length > 1 && (
          <div className="border-b p-3">
            <CaptionTrackSelect track={track.id} tracks={tracks} />
          </div>
        )}
        <EmptyTranscript imported={transcript !== null && transcript.lines.length > 0} />
      </div>
    );
  }
  return <TrackTranscript key={track.id} track={track} tracks={tracks} transcript={transcript} />;
}

function EmptyTranscript({ imported }: { imported: boolean }) {
  return (
    <div
      className="flex flex-1 flex-col items-center justify-center gap-2 p-6 text-center text-muted-foreground"
      data-testid="transcript-empty"
    >
      <FileText className="size-8 opacity-60" aria-hidden />
      <p className="font-medium text-foreground">{imported ? tt.noTimings : tt.empty}</p>
      <p className="text-xs">{imported ? tt.noTimingsHint : tt.emptyHint}</p>
      <Button
        size="sm"
        className="mt-2"
        data-testid="transcript-transcribe"
        onClick={() => openTranscriptionDialog({ keepFillers: true })}
      >
        <Sparkles aria-hidden />
        {tt.transcribe}
      </Button>
    </div>
  );
}

function TrackTranscript({
  track,
  tracks,
  transcript,
}: {
  track: TrackView_Serialize;
  tracks: readonly TrackView_Serialize[];
  transcript: Transcript;
}) {
  const speech = useSpeechScope();
  // Positions mean nothing once the words changed, so the selection goes with its transcript.
  const [stored, setStored] = useState<{ signature: string; selection: WordSelection } | null>(null);
  const selection = stored?.signature === transcript.signature ? stored.selection : null;
  const setSelection = (next: WordSelection | null) =>
    setStored(next && { signature: transcript.signature, selection: next });
  const count = selection ? selectionBounds(selection)[1] - selectionBounds(selection)[0] + 1 : 0;
  const { scope } = speech;
  const [fillersOpen, setFillersOpen] = useState(false);
  const canCut = scope !== null && count > 0 && !track.locked;

  const cut = async () => {
    if (!canCut || !selection) return;
    if (await cutWords(selectedRefs(transcript, selection), scope, false)) setStored(null);
  };

  if (fillersOpen) {
    return (
      <div className="flex min-h-0 flex-1 flex-col">
        <div className="shrink-0 border-b p-3">
          <SpeechScopeFields {...speech} />
        </div>
        <FillerList
          track={track.id}
          locked={track.locked}
          transcript={transcript}
          scope={scope}
          onClose={() => setFillersOpen(false)}
        />
      </div>
    );
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex shrink-0 flex-col gap-2 border-b p-3">
        <CaptionTrackSelect track={track.id} tracks={tracks} />
        <SpeechScopeFields {...speech} />
        <div className="flex flex-wrap gap-2">
          <Button
            size="xs"
            variant="outline"
            className="flex-1"
            disabled={!canCut}
            data-testid="transcript-cut"
            onClick={() => void cut()}
          >
            <Scissors aria-hidden />
            {count > 0 ? tt.cutCount(count) : tt.cut}
          </Button>
          <Button
            size="xs"
            variant="outline"
            className="flex-1"
            data-testid="transcript-fillers"
            onClick={() => setFillersOpen(true)}
          >
            {t.captions.fillers.open}
          </Button>
        </div>
        <p className="text-xs text-muted-foreground">{track.locked ? t.captions.locked : tt.help}</p>
      </div>
      <TranscriptText
        transcript={transcript}
        selection={selection}
        onSelect={setSelection}
        onCut={() => void cut()}
      />
      <p className="shrink-0 border-t px-3 py-1.5 text-xs text-muted-foreground">{tt.hideHint}</p>
    </div>
  );
}

/** The position of the word under the pointer. */
function wordUnder(event: PointerEvent): number | null {
  const word = event.target instanceof Element ? event.target.closest("[data-position]") : null;
  return word ? Number(word.getAttribute("data-position")) : null;
}

function TranscriptText({
  transcript,
  selection,
  onSelect,
  onCut,
}: {
  transcript: Transcript;
  selection: WordSelection | null;
  onSelect: (selection: WordSelection | null) => void;
  onCut: () => void;
}) {
  const id = useId();
  const dragging = useRef(false);
  const { words } = transcript;
  // Changes a few times a second while playing, not with every tick.
  const spoken = useStore(playheadStore, (s) => (s.state === "playing" ? wordAt(words, s.time) : null));
  const [from, to] = selection ? selectionBounds(selection) : [-1, -1];

  const onPointerDown = (event: PointerEvent) => {
    if (event.button !== 0) return;
    const position = wordUnder(event);
    const word = position === null ? undefined : words[position];
    if (position === null || !word) {
      onSelect(null);
      return;
    }
    dragging.current = true;
    if (event.shiftKey && selection) {
      onSelect({ ...selection, head: position });
      return;
    }
    onSelect({ anchor: position, head: position });
    seekTo(word.start, "exact");
  };

  const onPointerMove = (event: PointerEvent) => {
    if (!dragging.current) return;
    if (event.buttons === 0) {
      dragging.current = false;
      return;
    }
    const position = wordUnder(event);
    if (position !== null && selection && position !== selection.head)
      onSelect({ ...selection, head: position });
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (!selection || event.ctrlKey || event.metaKey || event.altKey) return;
    const step = event.key === "ArrowLeft" ? -1 : event.key === "ArrowRight" ? 1 : 0;
    if (step !== 0 && event.shiftKey) onSelect(extendSelection(selection, step, words.length));
    else if ((event.key === "Delete" || event.key === "Backspace") && !event.shiftKey) onCut();
    else if (event.key === "Escape") onSelect(null);
    else return;
    event.preventDefault();
  };

  return (
    <div
      role="listbox"
      aria-label={tt.label}
      aria-multiselectable
      aria-activedescendant={selection ? `${id}-${selection.head}` : undefined}
      tabIndex={0}
      className="min-h-0 flex-1 cursor-text overflow-y-auto p-3 leading-relaxed outline-none select-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset"
      data-testid="transcript-text"
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={() => {
        dragging.current = false;
      }}
      onKeyDown={onKeyDown}
    >
      {transcript.lines.map((line) => {
        const inside = (position: number) => position >= line.first && position < line.first + line.wordCount;
        const last = line.first + line.wordCount - 1;
        const touched = selection !== null && from <= last && to >= line.first;
        return (
          <Paragraph
            key={line.clip}
            id={id}
            line={line}
            from={touched ? Math.max(from, line.first) : -1}
            to={touched ? Math.min(to, last) : -1}
            spoken={spoken !== null && inside(spoken) ? spoken : -1}
          />
        );
      })}
    </div>
  );
}

type ParagraphProps = {
  id: string;
  line: TranscriptLine;
  /** Selected positions in this line, -1 for none. */
  from: number;
  to: number;
  /** Position of the spoken word in this line, -1 for none. */
  spoken: number;
};

/** Every project change builds new lines; a paragraph renders again only when it looks different. */
function sameParagraph(a: ParagraphProps, b: ParagraphProps): boolean {
  return (
    a.id === b.id &&
    a.from === b.from &&
    a.to === b.to &&
    a.spoken === b.spoken &&
    a.line.first === b.line.first &&
    a.line.parts.length === b.line.parts.length &&
    a.line.parts.every((part, i) => {
      const other = b.line.parts[i];
      return part.text === other?.text && part.timed === other.timed;
    })
  );
}

const Paragraph = memo(function Paragraph({ id, line, from, to, spoken }: ParagraphProps) {
  let next = line.first;
  return (
    <div
      role="group"
      className="mb-2 break-words [contain-intrinsic-size:auto_3rem] [content-visibility:auto]"
      data-testid="transcript-line"
    >
      {line.parts.map((part, i) => {
        if (!part.timed) {
          return part.text.trim() === "" ? (
            part.text
          ) : (
            <span key={i} className="cursor-default opacity-50" title={tt.untimed}>
              {part.text}
            </span>
          );
        }
        const position = next++;
        const selected = position >= from && position <= to;
        return (
          <span
            key={i}
            id={`${id}-${position}`}
            role="option"
            aria-selected={selected}
            data-position={position}
            data-testid="transcript-word"
            className={cn(
              "rounded-sm py-0.5 hover:bg-accent",
              position === spoken && "text-primary underline underline-offset-4",
              selected && "bg-primary/40 hover:bg-primary/40",
            )}
          >
            {part.text}
          </span>
        );
      })}
    </div>
  );
}, sameParagraph);
