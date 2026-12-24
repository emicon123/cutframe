/** A button that starts a sound job, and in its place the progress with Cancel while it runs. */
import type { ReactNode } from "react";

import { Button } from "@/components/ui/button";
import { t } from "@/i18n";

import { cancelSoundJob, type SoundJobRequest, startSoundJob, useSoundJobStore } from "./soundJobs";

export function SoundJobButton({
  request,
  disabled = false,
  testId,
  children,
}: {
  request: SoundJobRequest;
  disabled?: boolean;
  testId: string;
  children: ReactNode;
}) {
  const job = useSoundJobStore((s) => s.job);
  if (job?.request.kind === request.kind) {
    return (
      <div className="flex items-center justify-between gap-2 text-xs" data-testid={`${testId}-running`}>
        <span role="status" className="text-muted-foreground tabular-nums">
          {request.kind === "noise" ? t.soundJobs.learningNoise : t.soundJobs.normalizing}{" "}
          {job.progress !== null && t.mediaBin.job.percent(Math.floor(job.progress * 100))}
        </span>
        <Button variant="ghost" size="xs" onClick={cancelSoundJob}>
          {t.soundJobs.cancel}
        </Button>
      </div>
    );
  }
  return (
    <Button
      variant="outline"
      size="sm"
      className="w-full"
      disabled={disabled || job !== null}
      data-testid={testId}
      onClick={() => void startSoundJob(request)}
    >
      {children}
    </Button>
  );
}
