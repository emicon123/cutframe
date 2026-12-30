/**
 * *Highlights* (F4.12; design `auto-highlights-edit.md` §2, §8): finds the best parts of one video
 * clip, lists them best first and copies the checked ones to the end of the main track. The clips made
 * of them can be exported one by one.
 */
import { Play, Sparkles } from "lucide-react";
import { useEffect } from "react";
import { useStore } from "zustand";

import type {
  ClipView_Serialize,
  Highlight_Serialize,
  MediaView_Serialize,
  ProjectView_Serialize,
} from "@/bindings";
import { Button } from "@/components/ui/button";
import { openExportDialog } from "@/features/export/exportStore";
import { canAnalyse } from "@/features/framing/framingStore";
import { CheckField } from "@/features/inspector/fields";
import { inspectorItems } from "@/features/inspector/sections";
import { InlineJobProgress } from "@/features/jobs/InlineJobProgress";
import { MomentPicture } from "@/features/media-bin/MomentPicture";
import { jobStageText, t } from "@/i18n";
import { flicksToSeconds, formatClipDuration, formatTenths, secondsToFlicks } from "@/lib/time";
import { cn } from "@/lib/utils";
import { seekTo } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { selectionStore } from "@/stores/selectionStore";
import { setRange } from "@/stores/timelineViewStore";

import {
  type AddedClip,
  addHighlights,
  cancelAddingHighlights,
  cancelHighlightAnalysis,
  changeHighlightSettings,
  findAgain,
  LENGTHS,
  MAX_COUNT,
  rangeKey,
  setHighlightChecked,
  setVertical,
  startHighlightAnalysis,
  useHighlightStore,
} from "./highlightStore";
import { Hint, Intro, SelectField } from "./parts";
import { playTimeline } from "./playRange";

const th = t.auto.highlights;

const findClip = (project: ProjectView_Serialize, id: string | null): ClipView_Serialize | null =>
  project.tracks.flatMap((track) => track.clips).find((clip) => clip.id === id) ?? null;

export function HighlightsView() {
  const project = useProjectStore((s) => s.state?.project ?? null);
  const selection = useStore(selectionStore, (s) => s.clips);
  const job = useHighlightStore((s) => s.job);
  const analysis = useHighlightStore((s) => s.analysis);
  const chosen = useHighlightStore((s) => s.clip);
  if (!project) return null;

  if (job) {
    return (
      <div className="p-3">
        <InlineJobProgress
          label={jobStageText("ratingMoments")}
          progress={job.progress}
          cancelling={job.cancelling}
          onCancel={cancelHighlightAnalysis}
          testId="highlights-progress"
        />
      </div>
    );
  }

  const videos = inspectorItems(project, selection).filter(canAnalyse);
  const selected = videos.length === 1 ? (videos[0]?.clip ?? null) : null;
  // A review stays while other clips are selected; one picked in the clip menu replaces it.
  if (analysis && analysis.clip === chosen)
    return <Review project={project} clip={analysis.clip} selected={selected} />;
  const target = selected ?? findClip(project, chosen);
  return (
    <Intro icon={<Sparkles className="size-8 opacity-60" aria-hidden />} text={th.intro}>
      {target && (
        <>
          <p className="max-w-full truncate font-medium text-foreground" title={target.name}>
            {target.name}
          </p>
          <Button
            size="sm"
            data-testid="highlights-find"
            onClick={() => void startHighlightAnalysis(target.id)}
          >
            {th.find}
          </Button>
        </>
      )}
    </Intro>
  );
}

function Review({
  project,
  clip: clipId,
  selected,
}: {
  project: ProjectView_Serialize;
  clip: string;
  selected: ClipView_Serialize | null;
}) {
  const list = useHighlightStore((s) => s.list);
  const stale = useHighlightStore((s) => s.stale);
  const unchecked = useHighlightStore((s) => s.unchecked);
  const added = useHighlightStore((s) => s.added);
  const clip = findClip(project, clipId);

  // Another edit can make the analysis stale, and undoing it makes it fit again.
  useEffect(() => {
    findAgain();
    return useProjectStore.subscribe((s, previous) => {
      if (s.state?.project !== previous.state?.project) findAgain();
    });
  }, []);

  const clips = new Set(project.tracks.flatMap((track) => track.clips.map((each) => each.id)));
  // Undo or Delete takes an added clip away: its fragment can be added again.
  const addedTo = (highlight: Highlight_Serialize): AddedClip | null => {
    const made = added.get(rangeKey(highlight.range));
    return made && clips.has(made.clip) ? made : null;
  };
  const highlights = list?.highlights ?? [];
  const isChecked = (highlight: Highlight_Serialize) => !unchecked.has(rangeKey(highlight.range));
  const toAdd = highlights.filter((highlight) => isChecked(highlight) && !addedTo(highlight));
  const made = highlights.flatMap((highlight) => addedTo(highlight) ?? []);
  const unusable = stale || clip === null;
  const source = clip?.source;
  const media =
    source?.kind === "media" ? (project.media.find((item) => item.id === source.media) ?? null) : null;

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-y-auto">
      {unusable ? (
        <div className="flex shrink-0 flex-col items-start gap-2 border-b p-3" data-testid="highlights-stale">
          <p role="status" className="text-xs">
            {t.auto.stale}
          </p>
          {clip && (
            <Button
              size="xs"
              variant="outline"
              data-testid="highlights-again"
              onClick={() => void startHighlightAnalysis(clip.id)}
            >
              {t.auto.again}
            </Button>
          )}
        </div>
      ) : (
        <div className="flex shrink-0 flex-col gap-2 border-b p-3">
          <p className="truncate text-xs font-medium" title={clip.name}>
            {clip.name}
          </p>
          <Settings upright={project.settings.width * 16 === project.settings.height * 9} />
          <AddButton toAdd={toAdd} />
          {made.length > 0 && (
            <div role="status" className="text-xs" data-testid="highlights-added">
              <p>{t.auto.added}</p>
              {made.some((each) => each.centred) && (
                <p className="text-muted-foreground">
                  {th.centred(made.filter((each) => each.centred).length)}
                </p>
              )}
            </div>
          )}
          {list && highlights.length === 0 && <Hint testId="highlights-none">{th.empty}</Hint>}
          {list?.hasSound && !list.hasTranscript && highlights.length > 0 && <Hint>{th.noTranscript}</Hint>}
        </div>
      )}
      {selected && selected.id !== clipId && (
        <div className="shrink-0 border-b p-3">
          <Button
            size="xs"
            variant="outline"
            className="max-w-full"
            data-testid="highlights-find-selected"
            onClick={() => void startHighlightAnalysis(selected.id)}
          >
            <span className="truncate">{th.findIn(selected.name)}</span>
          </Button>
        </div>
      )}
      {highlights.length > 0 && (
        <ol
          aria-label={th.list}
          className={cn("shrink-0", unusable && "opacity-50")}
          inert={unusable}
          data-testid="highlights-list"
        >
          {highlights.map((highlight) => {
            const mine = addedTo(highlight);
            return (
              <Row
                key={rangeKey(highlight.range)}
                highlight={highlight}
                offset={clip?.start ?? 0}
                media={media}
                checked={isChecked(highlight)}
                // The in/out range belongs to the main timeline, which is what is exported.
                exportable={mine && project.openCompounds.length === 0 ? findClip(project, mine.clip) : null}
                added={mine !== null}
              />
            );
          })}
        </ol>
      )}
    </div>
  );
}

function Settings({ upright }: { upright: boolean }) {
  const maxLength = useHighlightStore((s) => s.maxLength);
  const count = useHighlightStore((s) => s.count);
  const vertical = useHighlightStore((s) => s.vertical);
  const busy = useHighlightStore((s) => s.addingBusy);
  return (
    <div className="flex flex-col gap-2 text-xs">
      <SelectField
        label={th.length}
        value={String(flicksToSeconds(maxLength))}
        options={LENGTHS.map((seconds) => ({ value: String(seconds), label: t.auto.seconds(seconds) }))}
        disabled={busy}
        testId="highlights-length"
        onChange={(seconds) => changeHighlightSettings({ maxLength: secondsToFlicks(Number(seconds)) })}
      />
      <SelectField
        label={th.count}
        value={String(count)}
        options={Array.from({ length: MAX_COUNT }, (_, i) => ({
          value: String(i + 1),
          label: String(i + 1),
        }))}
        disabled={busy}
        testId="highlights-count"
        onChange={(next) => changeHighlightSettings({ count: Number(next) })}
      />
      <CheckField
        label={th.vertical}
        checked={vertical}
        disabled={busy}
        testId="highlights-vertical"
        onChange={setVertical}
      />
      {vertical && !upright && <Hint testId="highlights-vertical-hint">{th.verticalHint}</Hint>}
    </div>
  );
}

function AddButton({ toAdd }: { toAdd: readonly Highlight_Serialize[] }) {
  const vertical = useHighlightStore((s) => s.vertical);
  const adding = useHighlightStore((s) => s.adding);
  const busy = useHighlightStore((s) => s.addingBusy);
  if (adding && vertical) {
    return (
      <InlineJobProgress
        label={jobStageText("findingSubject")}
        progress={adding.progress}
        cancelling={adding.cancelling}
        onCancel={cancelAddingHighlights}
        testId="highlights-adding"
      />
    );
  }
  return (
    <Button
      size="xs"
      disabled={busy || toAdd.length === 0}
      data-testid="highlights-add"
      onClick={() => void addHighlights(toAdd)}
    >
      {th.add(toAdd.length)}
    </Button>
  );
}

function Row({
  highlight,
  offset,
  media,
  checked,
  added,
  exportable,
}: {
  highlight: Highlight_Serialize;
  /** Where the clip starts on the timeline. */
  offset: number;
  media: MediaView_Serialize | null;
  checked: boolean;
  added: boolean;
  /** The clip made of the fragment, when it can be exported on its own. */
  exportable: ClipView_Serialize | null;
}) {
  const start = offset + highlight.range.start;
  const end = offset + highlight.range.end;
  const time = formatTenths(start);
  return (
    <li
      className="flex items-start gap-2 border-b px-3 py-2 text-xs hover:bg-accent/60"
      data-testid="highlight-row"
      data-start={highlight.range.start}
      data-end={highlight.range.end}
      data-added={added}
    >
      <input
        type="checkbox"
        aria-label={th.choose(time)}
        className="mt-1 size-3.5 shrink-0 accent-primary focus-visible:outline-2 focus-visible:outline-ring disabled:opacity-50"
        checked={checked || added}
        disabled={added}
        onChange={(event) => setHighlightChecked(highlight.range, event.target.checked)}
      />
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <button
          type="button"
          title={t.auto.goTo}
          className="flex w-full min-w-0 items-start gap-2 rounded-sm text-left focus-visible:outline-2 focus-visible:outline-ring"
          onClick={() => seekTo(start, "exact")}
        >
          {media && <MomentPicture item={media} time={highlight.picture} />}
          <span className="flex min-w-0 flex-1 flex-col gap-0.5">
            <span className="flex flex-wrap gap-x-2 tabular-nums">
              <span className="font-medium">{time}</span>
              <span className="text-muted-foreground">{formatClipDuration(end - start)}</span>
            </span>
            <span className="text-muted-foreground" data-testid="highlight-reasons">
              {highlight.reasons.map((reason) => th.reasons[reason]).join(", ")}
            </span>
          </span>
        </button>
        {highlight.text && <p className="line-clamp-2 break-words">{highlight.text}</p>}
        <div className="flex flex-wrap gap-1">
          <Button
            size="xs"
            variant="outline"
            data-testid="highlight-play"
            onClick={() => playTimeline(start, end)}
          >
            <Play aria-hidden />
            {th.play}
          </Button>
          {exportable && (
            <Button
              size="xs"
              variant="outline"
              data-testid="highlight-export"
              onClick={() => {
                setRange({ in: exportable.start, out: exportable.start + exportable.duration });
                void openExportDialog();
              }}
            >
              {th.export}
            </Button>
          )}
        </div>
      </div>
    </li>
  );
}
