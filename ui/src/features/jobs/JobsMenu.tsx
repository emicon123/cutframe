/**
 * The background jobs button in the top bar and its popover: one row per unfinished job (design
 * `performance.md` §7). The button subscribes to the number of jobs only and each row to its own
 * job, so progress events (10 Hz per job) re-render neither the top bar nor the other rows.
 */
import { ListTodo, X } from "lucide-react";
import { useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";

import { commands, type JobId } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTitle, PopoverTrigger } from "@/components/ui/popover";
import { usePreviewOccluder } from "@/features/preview/occlusion";
import { jobStageText, t } from "@/i18n";
import { run } from "@/stores/appStore";
import { useJobStore } from "@/stores/jobStore";

/** Asks Rust to stop the job; the row stays until the job leaves the list. */
async function cancelJob(id: JobId): Promise<void> {
  const { setCancelling } = useJobStore.getState();
  setCancelling(id, true);
  // `run` reports a failure and resolves with `undefined`; then the user can try again.
  if ((await run(commands.cancelJob(id))) === undefined) setCancelling(id, false);
}

export function JobsMenu() {
  const [open, setOpen] = useState(false);
  const count = useJobStore((s) => s.jobs.length);
  const contentRef = useRef<HTMLDivElement>(null);
  usePreviewOccluder(open);
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          variant="ghost"
          size="sm"
          aria-label={t.jobs.button(count)}
          title={t.jobs.title}
          data-testid="jobs-button"
        >
          <ListTodo className="size-4" aria-hidden />
          {count > 0 && <span className="text-xs tabular-nums">{count}</span>}
        </Button>
      </PopoverTrigger>
      <PopoverContent
        ref={contentRef}
        align="end"
        className="w-80 p-3"
        aria-label={t.jobs.title}
        data-testid="jobs-list"
      >
        <PopoverTitle className="mb-2 text-sm">{t.jobs.title}</PopoverTitle>
        {/* Cancel disables its button and then removes the row: keep the focus in the popover. */}
        <JobRows onCancel={() => contentRef.current?.focus()} />
      </PopoverContent>
    </Popover>
  );
}

function JobRows({ onCancel }: { onCancel: () => void }) {
  const ids = useJobStore(useShallow((s) => s.jobs.map((job) => job.id)));
  if (ids.length === 0) return <p className="text-xs text-muted-foreground">{t.jobs.empty}</p>;
  return (
    <ul className="flex max-h-80 flex-col gap-3 overflow-y-auto">
      {ids.map((id) => (
        <JobRow key={id} id={id} onCancel={onCancel} />
      ))}
    </ul>
  );
}

function JobRow({ id, onCancel }: { id: JobId; onCancel: () => void }) {
  const job = useJobStore(
    useShallow((s) => {
      const found = s.jobs.find((j) => j.id === id);
      if (!found) return null;
      const { stage, state, subject, cancelling, progress } = found;
      // Whole percents: smaller steps are not visible.
      return {
        stage,
        state,
        subject,
        cancelling,
        percent: progress === null ? null : Math.floor(progress * 100),
      };
    }),
  );
  if (!job) return null;
  const { stage, state, subject, cancelling, percent } = job;
  const label = jobStageText(stage);
  const name = subject === null ? label : t.jobs.named(label, subject);
  const status =
    state === "running"
      ? percent === null
        ? null
        : t.mediaBin.job.percent(percent)
      : state === "queued"
        ? t.jobs.queued
        : t.jobs.paused;

  return (
    <li
      data-testid={`job-row-${id}`}
      data-state={state}
      className="grid grid-cols-[1fr_auto] items-center gap-x-2 text-xs"
    >
      <div className="min-w-0">
        <div className="flex gap-2">
          <span className="min-w-0 flex-1 truncate" title={name}>
            {name}
          </span>
          {status !== null && <span className="shrink-0 text-muted-foreground tabular-nums">{status}</span>}
        </div>
        <div
          role="progressbar"
          aria-label={name}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={percent ?? undefined}
          className="mt-1.5 h-1 overflow-hidden rounded-full bg-muted"
        >
          <div className="h-full rounded-full bg-primary" style={{ width: `${percent ?? 0}%` }} />
        </div>
      </div>
      <Button
        variant="ghost"
        size="xs"
        aria-label={cancelling ? t.jobs.cancellingJob(name) : t.jobs.cancelJob(name)}
        disabled={cancelling}
        data-testid={`job-cancel-${id}`}
        onClick={() => {
          onCancel();
          void cancelJob(id);
        }}
      >
        <X aria-hidden />
        {cancelling ? t.mediaBin.job.cancelling : t.mediaBin.job.cancel}
      </Button>
    </li>
  );
}
