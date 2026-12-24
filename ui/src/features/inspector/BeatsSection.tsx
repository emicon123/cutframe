/**
 * Inspector → Beats (F3.20, F3.21; design `beats.md` §2): finds the beats of the selected music
 * clip as beat markers, and cuts the main track to the beats of its track.
 */
import { AudioLines, Scissors, Trash2 } from "lucide-react";
import { useEffect, useId, useRef } from "react";

import type { BeatCutMode } from "@/bindings";
import { Button } from "@/components/ui/button";
import { NativeSelect } from "@/components/ui/native-select";
import {
  cancelDetection,
  canShorten,
  clearBeats,
  clipBeats,
  cutToBeats,
  detectBeats,
  EVERY,
  setEvery,
  setMode,
  setOffset,
  tempoOf,
  trackBeats,
  useBeatStore,
} from "@/features/beats/beatStore";
import { InlineJobProgress } from "@/features/jobs/InlineJobProgress";
import { t } from "@/i18n";
import { useUiStore } from "@/stores/uiStore";

import type { SectionProps } from "./sections";

const tb = t.inspector.beats;

export function BeatsSection({ targets, project }: SectionProps) {
  const job = useBeatStore((s) => s.job);
  const requested = useUiStore((s) => s.beatsRequested);
  const root = useRef<HTMLDivElement>(null);
  const target = targets[0];

  // "Beats…" in the clip menu brings the section into view.
  useEffect(() => {
    if (!requested) return;
    root.current?.scrollIntoView({ block: "center" });
    useUiStore.getState().setBeatsRequested(false);
  }, [requested]);

  if (!target) return null;
  const { clip, track } = target;
  const beats = clipBeats(clip);
  const tempo = tempoOf(beats);
  return (
    <div ref={root} className="flex flex-col gap-2" data-testid="beats">
      {job ? (
        <InlineJobProgress
          label={tb.detecting}
          progress={job.progress}
          cancelling={job.cancelling}
          onCancel={cancelDetection}
          testId="beats-progress"
        />
      ) : (
        <div className="flex items-center gap-2">
          <Button
            size="xs"
            variant={beats.length > 0 ? "outline" : "default"}
            className="flex-1"
            disabled={track.locked}
            data-testid="beats-detect"
            onClick={() => void detectBeats(clip.id)}
          >
            <AudioLines aria-hidden />
            {beats.length > 0 ? tb.detectAgain : tb.detect}
          </Button>
          {beats.length > 0 && (
            <Button
              size="icon-xs"
              variant="ghost"
              aria-label={tb.clear}
              title={tb.clear}
              disabled={track.locked}
              data-testid="beats-clear"
              onClick={() => void clearBeats(clip.id)}
            >
              <Trash2 aria-hidden />
            </Button>
          )}
        </div>
      )}
      <p className="text-xs text-muted-foreground" data-testid="beats-count">
        {beats.length === 0
          ? tb.hint
          : [tb.count(beats.length), tempo === null ? null : tb.tempo(tempo)].filter(Boolean).join(" · ")}
      </p>
      {trackBeats(track) > 0 && <CutToBeat track={track} shorten={canShorten(project, track)} />}
    </div>
  );
}

function CutToBeat({
  track,
  shorten,
}: {
  track: SectionProps["targets"][number]["track"];
  shorten: boolean;
}) {
  const ids = { mode: useId(), every: useId(), offset: useId() };
  const { every, offset } = useBeatStore();
  const picked = useBeatStore((s) => s.mode);
  const mode = shorten ? picked : "split";
  return (
    <div role="group" aria-label={tb.cutTitle} className="flex flex-col gap-2 border-t pt-2">
      <Row id={ids.mode} label={tb.mode}>
        <NativeSelect
          id={ids.mode}
          className="h-7 min-w-0 flex-1 px-2 text-xs"
          value={mode}
          data-testid="beats-mode"
          onChange={(event) => setMode(event.target.value as BeatCutMode)}
        >
          <option value="shorten" disabled={!shorten}>
            {tb.modes.shorten}
          </option>
          <option value="split">{tb.modes.split}</option>
        </NativeSelect>
      </Row>
      <Row id={ids.every} label={tb.every}>
        <NativeSelect
          id={ids.every}
          className="h-7 min-w-0 flex-1 px-2 text-xs"
          value={every}
          data-testid="beats-every"
          onChange={(event) => setEvery(Number(event.target.value))}
        >
          {EVERY.map((step) => (
            <option key={step} value={step}>
              {tb.everyBeats(step)}
            </option>
          ))}
        </NativeSelect>
      </Row>
      {every > 1 && (
        <Row id={ids.offset} label={tb.from} title={tb.fromHint}>
          <NativeSelect
            id={ids.offset}
            className="h-7 min-w-0 flex-1 px-2 text-xs"
            value={offset}
            data-testid="beats-offset"
            onChange={(event) => setOffset(Number(event.target.value))}
          >
            {Array.from({ length: every }, (_, i) => (
              <option key={i} value={i}>
                {tb.beatNumber(i + 1)}
              </option>
            ))}
          </NativeSelect>
        </Row>
      )}
      <Button size="xs" data-testid="beats-cut" onClick={() => void cutToBeats(track.id, mode)}>
        <Scissors aria-hidden />
        {tb.cut}
      </Button>
      <p className="text-xs text-muted-foreground">
        {mode === "split" ? tb.modeHints.split : tb.modeHints.shorten}
        {!shorten && ` ${tb.onlySplit}`}
      </p>
    </div>
  );
}

function Row({
  id,
  label,
  title,
  children,
}: {
  id: string;
  label: string;
  title?: string;
  children: React.ReactNode;
}) {
  return (
    <div className="flex items-center gap-2" title={title}>
      <label htmlFor={id} className="w-20 shrink-0 text-xs text-muted-foreground">
        {label}
      </label>
      {children}
    </div>
  );
}
