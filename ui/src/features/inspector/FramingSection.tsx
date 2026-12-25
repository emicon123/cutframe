/**
 * Inspector → Framing (F3.34, F3.40, F3.41; design `motion-analysis.md` §9): steadies a shaky clip,
 * reframes clips for the canvas so that their subject stays in view, and splits a clip at its scene
 * cuts. Stabilising and scene cuts work on one clip, the reframe on every selected one.
 */
import { Scissors, UserRoundSearch } from "lucide-react";
import { type ReactNode, useId, useState } from "react";

import type { ProjectView_Serialize, StabilizeLevel } from "@/bindings";
import { Button } from "@/components/ui/button";
import { NativeSelect } from "@/components/ui/native-select";
import {
  autoReframe,
  canAnalyse,
  cancelFraming,
  framingDisabledReason,
  type FramingJob,
  type FramingKind,
  LEVELS,
  splitAtScenes,
  stabilize,
  useFramingStore,
  zoomPercent,
} from "@/features/framing/framingStore";
import { InlineJobProgress } from "@/features/jobs/InlineJobProgress";
import { regionLabel } from "@/features/tracking/regionName";
import { t } from "@/i18n";

import type { InspectorItem, SectionProps } from "./sections";

const tf = t.inspector.framing;

export function FramingSection({ targets, project }: SectionProps) {
  const [first] = targets;
  const single = targets.length === 1 ? first : undefined;
  const videos = targets.filter(canAnalyse);
  return (
    <div className="flex flex-col gap-3" data-testid="framing">
      {single && <StabilizeRow item={single} />}
      {videos.length > 0 && <ReframeRow items={videos} regions={project.trackedRegions} />}
      {single && canAnalyse(single) && <SceneCutsRow item={single} />}
    </div>
  );
}

/** The running job of `kind` when it works on one of `items`, and why a new one cannot start. */
function useFramingJob(kind: FramingKind, items: readonly InspectorItem[]) {
  const job = useFramingStore((s) => s[kind]);
  const own = job && items.some((item) => job.clips.includes(item.clip.id)) ? job : null;
  return { own, reason: framingDisabledReason(items, job) };
}

function StabilizeRow({ item }: { item: InspectorItem }) {
  const ts = tf.stabilize;
  const { own, reason } = useFramingJob("stabilize", [item]);
  const { clip } = item;
  const current = clip.visual?.stabilize ?? null;
  // Off and a level of a measured clip are plain edits: no analysis stands in their way.
  const disabled = (level: StabilizeLevel | null) =>
    item.track.locked || (level !== null && !clip.motionCovered && (reason !== null || !canAnalyse(item)));
  const outdated = current !== null && !clip.motionCovered && canAnalyse(item);
  return (
    <Row title={ts.title}>
      {own ? (
        <Progress kind="stabilize" job={own} label={ts.running} />
      ) : (
        <>
          <div role="group" aria-label={ts.title} className="flex gap-1">
            {[null, ...LEVELS].map((level) => {
              const active = (current?.level ?? null) === level;
              return (
                <Button
                  key={level ?? "off"}
                  size="xs"
                  variant={active ? "secondary" : "outline"}
                  className="flex-1"
                  aria-pressed={active}
                  disabled={disabled(level)}
                  data-testid={`stabilize-${level ?? "off"}`}
                  onClick={() => {
                    if (!active) void stabilize(clip, level);
                  }}
                >
                  {level === null ? ts.off : ts.levels[level]}
                </Button>
              );
            })}
          </div>
          {outdated && (
            <Button
              size="xs"
              variant="outline"
              disabled={reason !== null}
              data-testid="stabilize-again"
              onClick={() => void stabilize(clip, current.level)}
            >
              {ts.again}
            </Button>
          )}
          <Hint testId="stabilize-hint">
            {outdated
              ? ts.outdated
              : current
                ? ts.enlarged(zoomPercent(current.zoom))
                : clip.motionCovered
                  ? ts.hint
                  : (reason ?? ts.hint)}
          </Hint>
        </>
      )}
    </Row>
  );
}

function ReframeRow({
  items,
  regions,
}: {
  items: readonly InspectorItem[];
  regions: ProjectView_Serialize["trackedRegions"];
}) {
  const tr = tf.reframe;
  const id = useId();
  const { own, reason } = useFramingJob("reframe", items);
  const [picked, setPicked] = useState("");
  const [first] = items;
  const inside = new Set(items.length === 1 ? first?.clip.trackedRegions : []);
  const objects = regions.filter((region) => inside.has(region.id));
  // An object that was deleted, or belongs to the clip selected before, is not followed.
  const region = objects.find((each) => each.id === picked)?.id ?? null;
  return (
    <Row title={tr.title}>
      {own ? (
        <Progress kind="reframe" job={own} label={tr.running} />
      ) : (
        <>
          {objects.length > 0 && (
            <div className="flex items-center gap-2">
              <label htmlFor={id} className="w-20 shrink-0 text-xs text-muted-foreground">
                {tr.subject}
              </label>
              <NativeSelect
                id={id}
                className="h-7 min-w-0 flex-1 px-2 text-xs"
                value={region ?? ""}
                data-testid="reframe-subject"
                onChange={(event) => setPicked(event.target.value)}
              >
                <option value="">{tr.face}</option>
                {objects.map((object) => (
                  <option key={object.id} value={object.id}>
                    {regionLabel(object)}
                  </option>
                ))}
              </NativeSelect>
            </div>
          )}
          <Button
            size="xs"
            variant="outline"
            disabled={reason !== null}
            data-testid="reframe-button"
            onClick={() =>
              void autoReframe(
                items.map((item) => item.clip.id),
                region,
              )
            }
          >
            <UserRoundSearch aria-hidden />
            {tr.button(items.length)}
          </Button>
          <Hint testId="reframe-hint">{reason ?? tr.hint}</Hint>
        </>
      )}
    </Row>
  );
}

function SceneCutsRow({ item }: { item: InspectorItem }) {
  const ts = tf.scenes;
  const { own, reason } = useFramingJob("sceneCuts", [item]);
  return (
    <Row title={ts.title}>
      {own ? (
        <Progress kind="sceneCuts" job={own} label={ts.running} />
      ) : (
        <>
          <Button
            size="xs"
            variant="outline"
            disabled={reason !== null}
            data-testid="scene-cuts-button"
            onClick={() => void splitAtScenes(item.clip.id)}
          >
            <Scissors aria-hidden />
            {ts.button}
          </Button>
          <Hint testId="scene-cuts-hint">{reason ?? ts.hint}</Hint>
        </>
      )}
    </Row>
  );
}

function Row({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-2">
      <span className="text-xs font-medium">{title}</span>
      {children}
    </div>
  );
}

function Hint({ testId, children }: { testId: string; children: ReactNode }) {
  return (
    <p className="text-2xs text-muted-foreground" data-testid={testId}>
      {children}
    </p>
  );
}

function Progress({ kind, job, label }: { kind: FramingKind; job: FramingJob; label: string }) {
  return (
    <InlineJobProgress
      label={label}
      progress={job.progress}
      cancelling={job.cancelling}
      onCancel={() => cancelFraming(kind)}
      testId={`${kind}-progress`}
    />
  );
}
