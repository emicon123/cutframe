/**
 * Inspector → Effects → Upscale (F4.05, design `video-upscaling.md` §7): makes a copy of the clip's
 * video that is twice as large, in a background job. Once there is one, the eye switches the clip
 * between it and the original without a new run.
 */
import { Eye, EyeOff, Trash2, WandSparkles } from "lucide-react";
import { useEffect, useRef } from "react";

import { type ClipUpscaleView, commands } from "@/bindings";
import { Button } from "@/components/ui/button";
import { formatEta } from "@/features/export/eta";
import { InlineJobProgress } from "@/features/jobs/InlineJobProgress";
import { formatBytes } from "@/features/preferences/preferences";
import {
  cancelUpscale,
  canUpscale,
  estimatedBytes,
  startUpscale,
  type UpscaleJob,
  upscaleDisabledReason,
  useUpscaleStore,
} from "@/features/upscale/upscale";
import { t } from "@/i18n";
import { run } from "@/stores/appStore";
import { useUiStore } from "@/stores/uiStore";

import type { InspectorItem } from "./sections";

const tr = t.inspector.upscale;

export function UpscaleSection({ item }: { item: InspectorItem }) {
  const job = useUpscaleStore((s) => s.job);
  const requested = useUiStore((s) => s.upscaleRequested);
  const root = useRef<HTMLDivElement>(null);

  // "Upscale…" in the clip menu brings the section into view.
  useEffect(() => {
    if (!requested) return;
    root.current?.scrollIntoView({ block: "center" });
    useUiStore.getState().setUpscaleRequested(false);
  }, [requested]);

  if (!canUpscale(item)) return null;
  const { clip } = item;
  const running = job?.clip === clip.id;
  return (
    <div ref={root} className="flex flex-col gap-2 rounded-md border p-2" data-testid="upscale-section">
      <span className="text-xs font-medium">{tr.title}</span>
      {clip.upscale && <EnhancedRow item={item} upscale={clip.upscale} />}
      {running ? <Progress job={job} /> : !clip.upscale?.complete && <Start item={item} job={job} />}
    </div>
  );
}

function Progress({ job }: { job: UpscaleJob }) {
  const status = job.waiting ? t.jobs.paused : job.left === null ? null : formatEta(job.left);
  return (
    <>
      <InlineJobProgress
        label={tr.running}
        progress={job.progress}
        cancelling={job.cancelling}
        onCancel={cancelUpscale}
        testId="upscale-progress"
      />
      {status !== null && (
        <p className="text-2xs text-muted-foreground tabular-nums" data-testid="upscale-left">
          {status}
        </p>
      )}
    </>
  );
}

/** The new size, the button and what a run takes, or why there can be none. */
function Start({ item, job }: { item: InspectorItem; job: UpscaleJob | null }) {
  const offer = item.media?.upscale;
  const reason = upscaleDisabledReason(item, job);
  const size = t.export.summary.size;
  return (
    <>
      {offer && (
        <p className="text-xs tabular-nums" data-testid="upscale-size">
          {/* From the offer: `displayWidth` also has the pixel aspect in it. */}
          {tr.size(size(offer.width / 2, offer.height / 2), size(offer.width, offer.height))}
        </p>
      )}
      <Button
        size="xs"
        variant="outline"
        disabled={reason !== null}
        data-testid="upscale-button"
        onClick={() => void startUpscale(item.clip.id)}
      >
        <WandSparkles aria-hidden />
        {tr.button}
      </Button>
      <p className="text-2xs text-muted-foreground" data-testid="upscale-hint">
        {reason ?? tr.hint(formatBytes(String(Math.round(estimatedBytes(item)))))}
      </p>
    </>
  );
}

/** Which picture the clip shows, the switch, and taking the enhanced version out of the project. */
function EnhancedRow({ item, upscale }: { item: InspectorItem; upscale: ClipUpscaleView }) {
  const { clip, media, track } = item;
  const { id, shown, complete } = upscale;
  const action = shown ? tr.showOriginal : tr.showEnhanced;
  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-center gap-1">
        <span className="min-w-0 flex-1 truncate text-xs" data-testid="upscale-state">
          {shown ? tr.enhanced : tr.original}
        </span>
        <Button
          size="icon-xs"
          variant="ghost"
          aria-label={action}
          title={action}
          disabled={track.locked}
          data-testid="upscale-toggle"
          onClick={() => void run(commands.showUpscale(clip.id, id, !shown))}
        >
          {shown ? <Eye aria-hidden /> : <EyeOff aria-hidden />}
        </Button>
        <Button
          size="icon-xs"
          variant="ghost"
          aria-label={tr.remove}
          title={tr.remove}
          disabled={track.locked}
          data-testid="upscale-remove"
          onClick={() => media && void run(commands.removeUpscales(media.id))}
        >
          <Trash2 aria-hidden />
        </Button>
      </div>
      <p className="text-2xs text-muted-foreground">{tr.removeHint}</p>
      {!complete && (
        <p className="text-2xs text-destructive" data-testid="upscale-incomplete">
          {tr.incomplete}
        </p>
      )}
    </div>
  );
}
