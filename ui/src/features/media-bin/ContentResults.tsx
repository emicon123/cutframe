/**
 * The media panel in Content mode (F4.22, design `content-search.md` §7): the moments that fit the
 * description, or the picture picked with "Find similar", under a line on what was looked through
 * so far. Without the model it offers the download; the search by name works all the time.
 */
import { Download, Ellipsis, Images, Loader, Trash2, X } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";

import {
  type ContentMatch,
  type ContentQuery,
  type ContentSearchStatus_Serialize,
  FILMSTRIP_FRAME_HEIGHT,
  type MediaView_Serialize,
} from "@/bindings";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { formatBytes } from "@/features/preferences/preferences";
import { usePreviewOccluder } from "@/features/preview/occlusion";
import { t } from "@/i18n";
import { filmstripTileUrl } from "@/ipc/media";
import { formatDuration } from "@/lib/time";
import { cn } from "@/lib/utils";

import {
  cancelContentIndexing,
  clearContentResults,
  type ContentJob,
  deleteContentModels,
  mediaSignature,
  openMoment,
  refreshContentStatus,
  searchContent,
  shouldStartIndexing,
  startContentIndexing,
  useContentSearchStore,
} from "./contentSearch";
import { skimFrame, tileBackground } from "./skim";
import { Thumbnail } from "./Thumbnail";

/** Typing pauses this long before the description is searched for. */
const TYPING_MS = 350;

type Similar = { media: string; time: number };

export function ContentResults({
  media,
  text,
  onTextChange,
}: {
  media: MediaView_Serialize[];
  text: string;
  onTextChange: (text: string) => void;
}) {
  const status = useContentSearchStore((s) => s.status);
  const job = useContentSearchStore((s) => s.job);
  const startedFor = useContentSearchStore((s) => s.startedFor);
  const [similar, setSimilar] = useState<Similar | null>(null);
  const signature = mediaSignature(media);
  const description = text.trim();

  useEffect(() => void refreshContentStatus(), [signature]);

  // Looking through the media starts by itself while this mode is open.
  const start = shouldStartIndexing({ status, job, startedFor }, signature);
  useEffect(() => {
    if (start) void startContentIndexing(signature, false);
  }, [start, signature]);

  // A description typed after "Find similar" is the newer wish.
  const [typed, setTyped] = useState(description);
  if (typed !== description) {
    setTyped(description);
    if (description !== "") setSimilar(null);
  }

  const canSearch = status?.downloaded === true && status.searchable > 0;
  useSearch(canSearch, similar, description);

  if (!status) return <Message text={t.mediaBin.content.loading} />;
  if (!status.downloaded) {
    return job ? <Downloading job={job} /> : <DownloadOffer status={status} signature={signature} />;
  }
  const source = similar && media.find((item) => item.id === similar.media);
  return (
    <>
      {similar && (
        <div className="flex shrink-0 items-center gap-2 border-b px-3 py-1 text-xs">
          <Images className="size-3.5 shrink-0" aria-hidden />
          <span className="min-w-0 flex-1 truncate">
            {t.mediaBin.content.similarTo(source?.fileName ?? "", momentTime(source, similar.time))}
          </span>
          <Button
            variant="ghost"
            size="icon-xs"
            aria-label={t.mediaBin.content.clearSimilar}
            title={t.mediaBin.content.clearSimilar}
            onClick={() => setSimilar(null)}
          >
            <X aria-hidden />
          </Button>
        </div>
      )}
      <Matches
        media={media}
        status={status}
        indexing={job !== null}
        asked={similar !== null || description !== ""}
        onSimilar={(match) => {
          onTextChange("");
          setSimilar({ media: match.media, time: match.best });
        }}
      />
      <StatusLine status={status} job={job} signature={signature} />
    </>
  );
}

/** Asks for what the user wants now, again when more can be searched. */
function useSearch(enabled: boolean, similar: Similar | null, description: string) {
  const indexVersion = useContentSearchStore((s) => s.indexVersion);
  const { media, time } = similar ?? {};
  useEffect(() => {
    if (!enabled) return;
    let query: ContentQuery;
    if (media !== undefined && time !== undefined) query = { kind: "picture", media, time };
    else if (description !== "") query = { kind: "text", text: description };
    else {
      clearContentResults();
      return;
    }
    const timer = setTimeout(() => void searchContent(query), query.kind === "text" ? TYPING_MS : 0);
    return () => clearTimeout(timer);
  }, [enabled, media, time, description, indexVersion]);
}

function Message({ text, children }: { text: string; children?: ReactNode }) {
  return (
    <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-2 overflow-y-auto p-6 text-center text-xs text-muted-foreground">
      <p role="status">{text}</p>
      {children}
    </div>
  );
}

function DownloadOffer({ status, signature }: { status: ContentSearchStatus_Serialize; signature: string }) {
  const tc = t.mediaBin.content;
  return (
    <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3 overflow-y-auto p-6 text-center text-xs text-muted-foreground">
      <p className="font-medium text-foreground">{tc.offerTitle}</p>
      <p>{tc.offer(formatBytes(status.modelBytes))}</p>
      <Button
        size="sm"
        data-testid="content-download"
        onClick={() => void startContentIndexing(signature, true)}
      >
        <Download aria-hidden />
        {status.modelBytesOnDisk === "0" ? tc.download : tc.resumeDownload}
      </Button>
    </div>
  );
}

function Downloading({ job }: { job: ContentJob }) {
  return (
    <div className="flex min-h-0 flex-1 flex-col justify-center gap-2 p-6 text-xs text-muted-foreground">
      <JobRow job={job} label={t.mediaBin.content.downloading} />
    </div>
  );
}

function JobRow({ job, label }: { job: ContentJob; label: string }) {
  const percent = job.progress === null ? null : Math.round(job.progress * 100);
  return (
    <div className="flex min-w-0 flex-1 items-center gap-2" data-testid="content-job">
      <Loader className="size-3 shrink-0 animate-spin" aria-hidden />
      <span className="min-w-0 flex-1 truncate" title={label}>
        {job.cancelling ? t.mediaBin.job.cancelling : label}
      </span>
      <div
        role="progressbar"
        aria-label={label}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={percent ?? undefined}
        className="h-1 w-12 shrink-0 overflow-hidden rounded-full bg-muted"
      >
        <div
          className={cn("h-full rounded-full bg-primary", percent === null && "w-full animate-pulse")}
          style={percent === null ? undefined : { width: `${percent}%` }}
        />
      </div>
      {percent !== null && <span className="tabular-nums">{t.mediaBin.job.percent(percent)}</span>}
      <Button
        variant="ghost"
        size="icon-xs"
        aria-label={t.mediaBin.content.stop}
        title={t.mediaBin.content.stop}
        disabled={job.cancelling}
        onClick={cancelContentIndexing}
      >
        <X aria-hidden />
      </Button>
    </div>
  );
}

function StatusLine({
  status,
  job,
  signature,
}: {
  status: ContentSearchStatus_Serialize;
  job: ContentJob | null;
  signature: string;
}) {
  const [menuOpen, setMenuOpen] = useState(false);
  usePreviewOccluder(menuOpen);
  const tc = t.mediaBin.content;
  const total = status.searchable + status.pending;
  return (
    <div className="flex shrink-0 items-center gap-1 border-t py-1 pr-1 pl-3 text-xs text-muted-foreground">
      {job ? (
        <JobRow job={job} label={tc.indexing(status.searchable, total)} />
      ) : (
        <>
          <span className="min-w-0 flex-1 truncate" data-testid="content-status">
            {status.pending > 0 ? tc.stopped(status.searchable, total) : tc.ready(status.searchable)}
            {status.skipped > 0 && ` ${tc.skipped(status.skipped)}`}
          </span>
          {status.pending > 0 && (
            <Button variant="outline" size="xs" onClick={() => void startContentIndexing(signature, false)}>
              {tc.resume}
            </Button>
          )}
          <DropdownMenu open={menuOpen} onOpenChange={setMenuOpen}>
            <DropdownMenuTrigger asChild>
              <Button variant="ghost" size="icon-xs" aria-label={tc.more} title={tc.more}>
                <Ellipsis aria-hidden />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuItem onSelect={() => void deleteContentModels()}>
                <Trash2 aria-hidden />
                {tc.deleteModel(formatBytes(status.modelBytesOnDisk))}
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </>
      )}
    </div>
  );
}

function Matches({
  media,
  status,
  indexing,
  asked,
  onSimilar,
}: {
  media: MediaView_Serialize[];
  status: ContentSearchStatus_Serialize;
  indexing: boolean;
  /** Whether the user described or picked something. */
  asked: boolean;
  onSimilar: (match: ContentMatch) => void;
}) {
  const found = useContentSearchStore((s) => s.found);
  const searching = useContentSearchStore((s) => s.searching);
  const tc = t.mediaBin.content;
  if (status.searchable + status.pending === 0) return <Message text={tc.nothingToSearch} />;
  if (!asked) return <Message text={tc.hint} />;
  if (status.searchable === 0) return <Message text={indexing ? tc.wait : tc.notLookedThrough} />;
  if (!found) return <Message text={searching ? tc.searching : ""} />;

  const items = new Map(media.map((item) => [item.id, item]));
  const rows = found.matches.flatMap((match) => {
    const item = items.get(match.media);
    return item ? [{ match, item }] : [];
  });
  if (rows.length === 0) return <Message text={indexing ? tc.noneYet : tc.none} />;
  return (
    <ul
      className="min-h-0 flex-1 overflow-y-auto p-2"
      aria-label={tc.results}
      aria-busy={searching}
      data-testid="content-results"
    >
      {rows.map(({ match, item }) => (
        <MatchRow
          key={`${match.media}:${match.start}`}
          match={match}
          item={item}
          onSimilar={() => onSimilar(match)}
        />
      ))}
    </ul>
  );
}

/** The time of a moment in a video; a photo has none. */
const momentTime = (item: MediaView_Serialize | null | undefined, time: number): string | null =>
  item?.kind === "video" ? formatDuration(time) : null;

function MatchRow({
  match,
  item,
  onSimilar,
}: {
  match: ContentMatch;
  item: MediaView_Serialize;
  onSimilar: () => void;
}) {
  const tc = t.mediaBin.content;
  const start = momentTime(item, match.start);
  const end = momentTime(item, match.end);
  const range = start === null || end === null ? null : start === end ? start : tc.range(start, end);
  return (
    <li className="group relative">
      <button
        type="button"
        data-testid="content-match"
        title={tc.open}
        className="flex w-full items-center gap-2 rounded-sm px-2 py-1 pr-9 text-left outline-none hover:bg-accent/60 focus-visible:ring-2 focus-visible:ring-ring"
        onClick={() => openMoment(match)}
      >
        <MomentPicture item={item} time={match.best} />
        <span className="min-w-0 flex-1">
          <span className="block truncate">{item.fileName}</span>
          <span className="block truncate text-xs text-muted-foreground tabular-nums">
            {range ?? t.mediaBin.kinds[item.kind]}
          </span>
        </span>
      </button>
      <Button
        variant="ghost"
        size="icon-xs"
        className="absolute top-1/2 right-2 -translate-y-1/2 opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
        aria-label={tc.findSimilarTo(item.fileName, start)}
        title={tc.findSimilar}
        onClick={onSimilar}
      >
        <Images aria-hidden />
      </Button>
    </li>
  );
}

/** The filmstrip frame nearest to `time`, or the poster where there is no filmstrip. */
function MomentPicture({ item, time }: { item: MediaView_Serialize; time: number }) {
  const layout = item.filmstrip;
  const frame = layout && item.duration ? skimFrame(layout, time / item.duration) : null;
  if (!layout || !frame) return <Thumbnail item={item} className="aspect-video w-20 shrink-0" />;
  return (
    <span className="flex aspect-video w-20 shrink-0 justify-center overflow-hidden rounded-sm bg-muted">
      <span
        className="h-full max-w-full bg-no-repeat"
        data-testid="content-frame"
        style={{
          aspectRatio: `${layout.frameWidth} / ${FILMSTRIP_FRAME_HEIGHT}`,
          backgroundImage: `url("${filmstripTileUrl(item, frame.tile)}")`,
          ...tileBackground(frame),
        }}
      />
    </span>
  );
}
