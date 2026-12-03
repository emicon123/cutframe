/**
 * The *Captions* tab of the left panel (F3.02; design `captions.md` §2): the caption tracks of the
 * project, one row per caption in time order with editable start, end and text, split, merge and
 * delete, the position of the whole track, auto captions, import and export. Every edit is a Rust
 * command; the rows show the model.
 */
import { Captions, ChevronDown, Download, Merge, Scissors, Sparkles, Trash2, Upload } from "lucide-react";
import { type KeyboardEvent, type PointerEvent, type ReactNode, useRef, useState } from "react";
import { useStore } from "zustand";

import {
  type ClipId,
  commands,
  type Edge,
  type FrameRate,
  type SubtitleFormat,
  type Time,
  type TrackView_Serialize,
} from "@/bindings";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { NativeSelect } from "@/components/ui/native-select";
import { SliderField, ValueField } from "@/features/inspector/fields";
import { formatDecimal } from "@/features/inspector/transformValues";
import { parseNumber } from "@/features/inspector/values";
import { usePreviewOccluder } from "@/features/preview/occlusion";
import { isTextEntry } from "@/features/editor/shortcuts";
import { useTextEditor } from "@/features/text/useTextEditor";
import { t } from "@/i18n";
import { beginGesture } from "@/ipc/gesture";
import { formatTimecode, parseTimecode } from "@/lib/time";
import { cn } from "@/lib/utils";
import { seekTo } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { selectionStore, setSelection } from "@/stores/selectionStore";

import {
  deleteCaptions,
  exportSubtitles,
  importSubtitles,
  mergeCaptions,
  splitCaption,
} from "./captionActions";
import {
  canSplitAt,
  captionRows,
  captionTracks,
  type CaptionRow,
  mergeTargets,
  pickTrack,
  trackCaptionIds,
  trackPositionY,
  utf8Offset,
} from "./captions";
import { openTranscriptionDialog, setCaptionTrack, setCaret, useCaptionStore } from "./captionStore";

const SUBTITLE_FORMATS: readonly SubtitleFormat[] = ["srt", "txt"];

export function CaptionsPanel({ tabs }: { tabs?: ReactNode }) {
  const tracks = useProjectStore((s) => s.state?.project.tracks);
  const rate = useProjectStore((s) => s.state?.project.settings.frameRate);
  const preferred = useCaptionStore((s) => s.track);
  const track = tracks ? pickTrack(tracks, preferred) : null;
  const captions = tracks ? captionTracks(tracks) : [];

  return (
    <section
      className="flex h-full flex-col bg-panel"
      aria-label={t.captions.title}
      // Delete and Ctrl+M act on the caption rows here, not on the timeline selection.
      data-shortcut-scope="captions"
    >
      <header className="flex h-9 shrink-0 items-center justify-between gap-1 border-b px-3">
        {tabs ?? <h2 className="font-semibold">{t.captions.title}</h2>}
        <div className="flex items-center gap-0.5">
          <Button
            variant="ghost"
            size="icon-sm"
            aria-label={t.captions.autoCaptions}
            title={t.captions.autoCaptionsTip}
            disabled={!tracks}
            onClick={openTranscriptionDialog}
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
      {track && rate ? (
        <TrackCaptions track={track} tracks={captions} rate={rate} />
      ) : (
        <EmptyState disabled={!tracks} />
      )}
    </section>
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
        <Button size="sm" disabled={disabled} onClick={openTranscriptionDialog}>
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

/** Position in percent of the canvas height from the centre (the model's -0.5..=0.5). */
const formatPercent = (value: number) => formatDecimal(value * 100, 0);
const parsePercent = (text: string) => {
  const value = parseNumber(text);
  return value === null ? null : Math.min(0.5, Math.max(-0.5, value / 100));
};

function TrackCaptions({
  track,
  tracks,
  rate,
}: {
  track: TrackView_Serialize;
  tracks: TrackView_Serialize[];
  rate: FrameRate;
}) {
  const rows = captionRows(track);
  const ids = trackCaptionIds(track);
  const selected = useStore(selectionStore, (s) => s.clips);
  const anchor = useRef<ClipId | null>(null);

  const select = (row: CaptionRow, event: { ctrlKey: boolean; metaKey: boolean; shiftKey: boolean }) => {
    const own = selected.filter((id) => rows.some((r) => r.id === id));
    if (event.shiftKey && anchor.current) {
      const from = rows.findIndex((r) => r.id === anchor.current);
      const to = rows.findIndex((r) => r.id === row.id);
      if (from >= 0 && to >= 0) {
        const [lo, hi] = from < to ? [from, to] : [to, from];
        setSelection(rows.slice(lo, hi + 1).map((r) => r.id));
        return;
      }
    }
    anchor.current = row.id;
    if (event.ctrlKey || event.metaKey) {
      setSelection(own.includes(row.id) ? own.filter((id) => id !== row.id) : [...own, row.id]);
      return;
    }
    setSelection([row.id]);
    seekTo(row.start, "exact");
  };

  /** The rows an action on `row` covers: the selection when `row` is in it, else `row` alone. */
  const targetsOf = (row: CaptionRow): ClipId[] => {
    const own = selected.filter((id) => rows.some((r) => r.id === id));
    return own.includes(row.id) ? own : [row.id];
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex shrink-0 flex-col gap-2 border-b p-3">
        {tracks.length > 1 && (
          <NativeSelect
            aria-label={t.captions.track}
            className="h-7 text-xs"
            value={track.id}
            onChange={(event) => setCaptionTrack(event.target.value)}
          >
            {tracks.map((each) => (
              <option key={each.id} value={each.id}>
                {each.name}
              </option>
            ))}
          </NativeSelect>
        )}
        <SliderField
          // A new track starts a new slider gesture.
          key={track.id}
          label={t.captions.position}
          value={trackPositionY(track)}
          disabled={track.locked || ids.length === 0}
          min={-0.5}
          max={0.5}
          step={0.01}
          format={formatPercent}
          parse={parsePercent}
          unit={t.inspector.units.percent}
          send={(value, phase) =>
            commands.setClipProperty(ids, { property: "positionY", value }, null, phase)
          }
        />
        {track.locked && <p className="text-xs text-muted-foreground">{t.captions.locked}</p>}
      </div>
      {rows.length === 0 ? (
        <p className="p-3 text-muted-foreground">{t.captions.noLines}</p>
      ) : (
        <ol aria-label={t.captions.list} className="min-h-0 flex-1 overflow-y-auto">
          {rows.map((row) => (
            <CaptionRowView
              key={row.id}
              row={row}
              rate={rate}
              locked={track.locked}
              selected={selected.includes(row.id)}
              mergeWith={mergeTargets(rows, targetsOf(row))}
              onSelect={(event) => select(row, event)}
              onDelete={() => deleteCaptions(targetsOf(row))}
            />
          ))}
        </ol>
      )}
    </div>
  );
}

type Modifiers = { ctrlKey: boolean; metaKey: boolean; shiftKey: boolean };

function CaptionRowView({
  row,
  rate,
  locked,
  selected,
  mergeWith,
  onSelect,
  onDelete,
}: {
  row: CaptionRow;
  rate: FrameRate;
  locked: boolean;
  selected: boolean;
  /** What *Merge* sends for this row, `null` when it cannot merge. */
  mergeWith: ClipId[] | null;
  onSelect: (event: Modifiers) => void;
  onDelete: () => void;
}) {
  const editor = useTextEditor(row.id, row.text);
  const field = useRef<HTMLTextAreaElement>(null);
  // The commit started by the field's blur: a split or merge waits for it, so Rust splits the text
  // the user sees.
  const pending = useRef<Promise<boolean>>(Promise.resolve(true));
  const [splitAt, setSplitAt] = useState<number | null>(null);

  const settle = async () => {
    await pending.current;
    await editor.commit();
  };

  const trackCaret = () => {
    const element = field.current;
    if (!element) return;
    const index = element.selectionStart;
    const ok = element.selectionStart === element.selectionEnd && canSplitAt(element.value, index);
    const at = ok ? utf8Offset(element.value, index) : null;
    setSplitAt(at);
    setCaret(at === null ? null : { clip: row.id, at });
  };

  const split = async () => {
    if (splitAt === null) return;
    await settle();
    await splitCaption(row.id, splitAt);
  };

  const merge = async () => {
    if (!mergeWith) return;
    await settle();
    await mergeCaptions(mergeWith);
  };

  const onRowKeyDown = (event: KeyboardEvent<HTMLLIElement>) => {
    if (locked || event.nativeEvent.isComposing) return;
    const ctrl = event.ctrlKey || event.metaKey;
    if (ctrl && !event.shiftKey && !event.altKey && event.key.toLowerCase() === "m") {
      event.preventDefault();
      void merge();
    } else if (event.key === "Delete" && !event.shiftKey && !isTextEntry(event.target)) {
      event.preventDefault();
      onDelete();
    }
  };

  const onFieldKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (editor.composing() || event.nativeEvent.isComposing) return;
    const ctrl = event.ctrlKey || event.metaKey;
    if (event.key === "Escape") {
      event.preventDefault();
      void editor.cancel();
      event.currentTarget.blur();
    } else if (event.key === "Enter" && ctrl && event.shiftKey) {
      event.preventDefault();
      void split();
    } else if (event.key === "Enter" && ctrl) {
      event.preventDefault();
      event.currentTarget.blur();
    }
  };

  return (
    <li
      aria-label={t.captions.rowLabel(row.number)}
      aria-current={selected || undefined}
      className={cn(
        "flex flex-col gap-1.5 border-b px-3 py-2 [contain-intrinsic-size:auto_6rem] [content-visibility:auto]",
        selected && "bg-accent/60",
      )}
      onPointerDown={(event: PointerEvent<HTMLLIElement>) => {
        if (event.button === 0) onSelect(event);
      }}
      onFocus={() => {
        if (!selected) onSelect({ ctrlKey: false, metaKey: false, shiftKey: false });
      }}
      onKeyDown={onRowKeyDown}
    >
      <div className="flex items-center gap-1.5">
        <span className="w-6 shrink-0 text-xs text-muted-foreground tabular-nums">{row.number}</span>
        <TimeField
          label={t.captions.startOf(row.number)}
          clip={row.id}
          edge="start"
          value={row.start}
          rate={rate}
          disabled={locked}
        />
        <span aria-hidden className="text-muted-foreground">
          –
        </span>
        <TimeField
          label={t.captions.endOf(row.number)}
          clip={row.id}
          edge="end"
          value={row.end}
          rate={rate}
          disabled={locked}
        />
        <div className="ml-auto flex items-center">
          <Button
            variant="ghost"
            size="icon-xs"
            aria-label={t.captions.splitOf(row.number)}
            title={t.captions.split}
            disabled={locked || splitAt === null}
            // Keeps the caret: the button must not take focus before the split reads it.
            onPointerDown={(event) => event.preventDefault()}
            onClick={() => void split()}
          >
            <Scissors aria-hidden />
          </Button>
          <Button
            variant="ghost"
            size="icon-xs"
            aria-label={
              mergeWith && mergeWith.length > 2
                ? t.captions.mergeSelected(mergeWith.length)
                : t.captions.mergeNextOf(row.number)
            }
            title={t.captions.mergeNext}
            disabled={locked || mergeWith === null}
            onClick={() => void merge()}
          >
            <Merge aria-hidden />
          </Button>
          <Button
            variant="ghost"
            size="icon-xs"
            aria-label={t.captions.deleteOf(row.number)}
            title={t.captions.delete}
            disabled={locked}
            onClick={onDelete}
          >
            <Trash2 aria-hidden />
          </Button>
        </div>
      </div>
      <textarea
        ref={field}
        aria-label={t.captions.textOf(row.number)}
        title={t.captions.editorHint}
        rows={1}
        value={editor.value}
        disabled={locked}
        spellCheck
        className="field-sizing-content min-h-8 w-full resize-none rounded-md border border-input bg-background px-2 py-1 text-sm outline-none focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 disabled:opacity-50"
        onChange={(event) => {
          editor.onChange(event);
          trackCaret();
        }}
        onCompositionStart={editor.onCompositionStart}
        onCompositionEnd={editor.onCompositionEnd}
        onKeyDown={onFieldKeyDown}
        onKeyUp={trackCaret}
        onSelect={trackCaret}
        onBlur={() => {
          pending.current = editor.commit();
        }}
      />
    </li>
  );
}

/** A caption edge as a timecode: a typed value is one `trimClip` commit (clamped by Rust). */
function TimeField({
  label,
  clip,
  edge,
  value,
  rate,
  disabled,
}: {
  label: string;
  clip: ClipId;
  edge: Edge;
  value: Time;
  rate: FrameRate;
  disabled: boolean;
}) {
  return (
    <span title={t.captions.timecodeHint}>
      <ValueField<Time>
        aria-label={label}
        className="w-24"
        inputMode="text"
        value={value}
        disabled={disabled}
        format={(time) => formatTimecode(time, rate)}
        parse={(text) => parseTimecode(text, rate)}
        onCommit={(time) =>
          void beginGesture<Time>((next, phase) => commands.trimClip(clip, edge, next, false, phase)).commit(
            time,
          )
        }
      />
    </span>
  );
}
