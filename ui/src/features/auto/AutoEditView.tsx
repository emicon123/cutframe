/**
 * *Auto edit* (F4.13; design `auto-highlights-edit.md` §2, §8): cuts the media chosen in the media
 * panel to a song. The edit is shown as a storyboard first; a moment can be played, or replaced by
 * the next best one, before anything on the timeline changes.
 */
import { Clapperboard, X } from "lucide-react";
import { useEffect } from "react";

import type { AutoEditPace, AutoEditSegment, MediaView_Serialize, ProjectView_Serialize } from "@/bindings";
import { Button } from "@/components/ui/button";
import { CheckField } from "@/features/inspector/fields";
import { InlineJobProgress } from "@/features/jobs/InlineJobProgress";
import { MomentPicture } from "@/features/media-bin/MomentPicture";
import { Thumbnail } from "@/features/media-bin/Thumbnail";
import { jobStageText, t } from "@/i18n";
import { flicksToSeconds, formatClipDuration, formatTenths, secondsToFlicks } from "@/lib/time";
import { cn } from "@/lib/utils";
import { previewMedia } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";

import {
  cancelAutoEditAnalysis,
  changeAutoEditSettings,
  createAutoEdit,
  editableMedia,
  EDIT_LENGTHS,
  excludeMoment,
  planAgain,
  prepareAutoEdit,
  setMusic,
  songOf,
  useAutoEditStore,
} from "./autoEditStore";
import { Hint, Intro, SelectField } from "./parts";
import { playMedia } from "./playRange";

const te = t.auto.edit;
const PACES: readonly AutoEditPace[] = ["fast", "medium", "slow"];
/** The select's value for the whole song. */
const WHOLE = "song";

export function AutoEditView() {
  const project = useProjectStore((s) => s.state?.project ?? null);
  const chosen = useAutoEditStore((s) => s.media);
  const music = useAutoEditStore((s) => s.music);
  const analysis = useAutoEditStore((s) => s.analysis);
  const stale = useAutoEditStore((s) => s.stale);
  const job = useAutoEditStore((s) => s.job);
  if (!project) return null;

  const media = editableMedia(project.media, chosen);
  const { songs, song } = songOf(project.media, music);
  if (chosen.length === 0 && !job)
    return <Intro icon={<Clapperboard className="size-8 opacity-60" aria-hidden />} text={te.intro} />;

  // Another song needs another analysis; the pictures are remembered, so that is quick.
  const reviewing = !job && analysis !== null && (stale || analysis.music === song?.id);
  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-y-auto">
      <div className="flex shrink-0 flex-col gap-2 border-b p-3">
        <ul aria-label={te.media} className="flex max-h-24 flex-wrap gap-1 overflow-y-auto">
          {media.map((item) => (
            <li key={item.id} title={item.fileName} data-testid="auto-edit-media">
              <Thumbnail item={item} className="aspect-video w-12" />
              <span className="sr-only">{item.fileName}</span>
            </li>
          ))}
        </ul>
        {song ? (
          <SelectField
            label={te.music}
            value={song.id}
            options={songs.map((item) => ({ value: item.id, label: item.fileName }))}
            disabled={job !== null}
            testId="auto-edit-music"
            onChange={setMusic}
          />
        ) : (
          <Hint testId="auto-edit-no-music">{te.noMusic}</Hint>
        )}
        {job ? (
          <InlineJobProgress
            label={jobStageText("ratingMoments")}
            progress={job.progress}
            cancelling={job.cancelling}
            onCancel={cancelAutoEditAnalysis}
            testId="auto-edit-progress"
          />
        ) : (
          !reviewing && (
            <Button
              size="xs"
              disabled={!song || media.length === 0}
              data-testid="auto-edit-prepare"
              onClick={() => {
                if (song)
                  void prepareAutoEdit(
                    media.map((item) => item.id),
                    song.id,
                  );
              }}
            >
              {te.prepare}
            </Button>
          )
        )}
      </div>
      {reviewing && (
        <Review
          project={project}
          onAnalyse={
            song && media.length > 0
              ? () =>
                  void prepareAutoEdit(
                    media.map((item) => item.id),
                    song.id,
                  )
              : null
          }
        />
      )}
    </div>
  );
}

function Review({ project, onAnalyse }: { project: ProjectView_Serialize; onAnalyse: (() => void) | null }) {
  const planned = useAutoEditStore((s) => s.planned);
  const settings = useAutoEditStore((s) => s.settings);
  const stale = useAutoEditStore((s) => s.stale);
  const creating = useAutoEditStore((s) => s.creating);
  const created = useAutoEditStore((s) => s.created);

  // Removing a medium makes the analysis stale, and undoing that makes it fit again.
  useEffect(() => {
    planAgain();
    return useProjectStore.subscribe((s, previous) => {
      if (s.state?.project !== previous.state?.project) planAgain();
    });
  }, []);

  const plan = planned?.plan ?? null;
  const media = new Map(project.media.map((item) => [item.id, item]));
  const wanted = new Set(created);
  const onTimeline = project.tracks.some((track) => track.clips.some((clip) => wanted.has(clip.id)));
  return (
    <>
      {stale ? (
        <div className="flex shrink-0 flex-col items-start gap-2 border-b p-3" data-testid="auto-edit-stale">
          <p role="status" className="text-xs">
            {t.auto.stale}
          </p>
          <AgainButton onAnalyse={onAnalyse} />
        </div>
      ) : (
        <div className="flex shrink-0 flex-col gap-2 border-b p-3 text-xs">
          <SelectField
            label={te.pace}
            value={settings.pace}
            options={PACES.map((pace) => ({ value: pace, label: te.paces[pace] }))}
            disabled={creating}
            testId="auto-edit-pace"
            onChange={(pace) => changeAutoEditSettings({ pace })}
          />
          <SelectField
            label={te.length}
            value={settings.length === null ? WHOLE : String(flicksToSeconds(settings.length))}
            options={[
              ...EDIT_LENGTHS.map((seconds) => ({ value: String(seconds), label: t.auto.seconds(seconds) })),
              { value: WHOLE, label: te.wholeSong },
            ]}
            disabled={creating}
            testId="auto-edit-length"
            onChange={(length) =>
              changeAutoEditSettings({ length: length === WHOLE ? null : secondsToFlicks(Number(length)) })
            }
          />
          <CheckField
            label={te.keepSound}
            checked={settings.keepSound}
            disabled={creating}
            testId="auto-edit-keep-sound"
            onChange={(keepSound) => changeAutoEditSettings({ keepSound })}
          />
          {onTimeline ? (
            <p role="status" data-testid="auto-edit-created">
              {t.auto.added}
            </p>
          ) : (
            <Button
              size="xs"
              // Only a plan with the settings on screen is the reviewed one.
              disabled={creating || !plan || plan.segments.length === 0 || planned?.settings !== settings}
              data-testid="auto-edit-create"
              onClick={() => void createAutoEdit()}
            >
              {te.create}
            </Button>
          )}
          {plan && plan.segments.length === 0 && (
            <>
              <Hint testId="auto-edit-none">{te.empty}</Hint>
              {settings.excluded.length > 0 && <AgainButton onAnalyse={onAnalyse} />}
            </>
          )}
          {plan && plan.bpm === null && plan.segments.length > 0 && (
            <Hint testId="auto-edit-no-beat">{te.noBeat}</Hint>
          )}
          {plan?.endsEarly && plan.segments.length > 0 && (
            <Hint testId="auto-edit-ends-early">{te.endsEarly(formatTenths(plan.duration))}</Hint>
          )}
        </div>
      )}
      {plan && (
        <div
          className={cn("flex shrink-0 flex-col gap-3 p-3", stale && "opacity-50")}
          inert={stale || creating}
        >
          <ol
            aria-label={te.storyboard}
            className="grid grid-cols-[repeat(auto-fill,minmax(5rem,1fr))] gap-2"
            data-testid="auto-edit-storyboard"
          >
            {plan.segments.map((segment) => (
              <Segment key={segment.start} segment={segment} item={media.get(segment.moment.media) ?? null} />
            ))}
          </ol>
          {plan.unused.length > 0 && (
            <ul
              aria-label={te.unusedLabel}
              className="flex flex-col gap-0.5 text-xs"
              data-testid="auto-edit-unused"
            >
              {plan.unused.map(({ media: id, reason }) => (
                <li key={id} className="flex gap-2">
                  <span className="min-w-0 flex-1 truncate" title={media.get(id)?.fileName}>
                    {media.get(id)?.fileName}
                  </span>
                  <span className="shrink-0 text-muted-foreground">{te.unused[reason]}</span>
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
    </>
  );
}

/** Also brings back the moments the user replaced. */
function AgainButton({ onAnalyse }: { onAnalyse: (() => void) | null }) {
  return (
    <Button
      size="xs"
      variant="outline"
      disabled={!onAnalyse}
      data-testid="auto-edit-again"
      onClick={() => onAnalyse?.()}
    >
      {t.auto.again}
    </Button>
  );
}

function Segment({ segment, item }: { segment: AutoEditSegment; item: MediaView_Serialize | null }) {
  const { moment, sourceIn, duration } = segment;
  const length = formatClipDuration(duration);
  return (
    <li
      className="relative"
      data-testid="auto-edit-segment"
      data-media={moment.media}
      data-sample={moment.sample}
      data-start={segment.start}
      data-duration={duration}
    >
      <button
        type="button"
        title={te.play}
        aria-label={te.playSegment(item?.fileName ?? "", length)}
        className="flex w-full flex-col gap-0.5 rounded-sm text-left text-xs focus-visible:outline-2 focus-visible:outline-ring"
        onClick={() => {
          if (item?.kind === "video") playMedia(item.id, sourceIn, sourceIn + duration);
          else previewMedia(moment.media);
        }}
      >
        {item && <MomentPicture item={item} time={moment.sample} className="w-full" />}
        <span className="text-muted-foreground tabular-nums">{length}</span>
      </button>
      <Button
        size="icon-xs"
        variant="secondary"
        className="absolute top-0.5 right-0.5 size-5"
        aria-label={te.another}
        title={te.another}
        data-testid="auto-edit-another"
        onClick={() => excludeMoment(moment)}
      >
        <X aria-hidden />
      </Button>
    </li>
  );
}
