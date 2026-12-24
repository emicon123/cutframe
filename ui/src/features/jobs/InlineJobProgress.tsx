import { Button } from "@/components/ui/button";
import { t } from "@/i18n";
import { cn } from "@/lib/utils";

/** A running job inside a panel: what it does, a progress bar and Cancel. */
export function InlineJobProgress({
  label,
  progress,
  cancelling,
  onCancel,
  testId,
}: {
  label: string;
  /** 0..=1, `null` while unknown. */
  progress: number | null;
  cancelling: boolean;
  onCancel: () => void;
  /** `data-testid` of the bar; the button gets `<testId>-cancel`. */
  testId: string;
}) {
  const tj = t.mediaBin.job;
  const percent = progress === null ? null : Math.round(Math.min(1, Math.max(0, progress)) * 100);
  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex items-baseline justify-between gap-2 text-xs">
        <span>{label}</span>
        <span className="text-muted-foreground tabular-nums">
          {percent === null ? "" : tj.percent(percent)}
        </span>
      </div>
      <div
        role="progressbar"
        aria-label={label}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={percent ?? undefined}
        className="h-1.5 overflow-hidden rounded-full bg-muted"
        data-testid={testId}
      >
        <div
          className={cn("h-full bg-primary transition-[width]", percent === null && "w-1/3 animate-pulse")}
          style={percent === null ? undefined : { width: `${percent}%` }}
        />
      </div>
      <div>
        <Button
          size="xs"
          variant="outline"
          disabled={cancelling}
          data-testid={`${testId}-cancel`}
          onClick={onCancel}
        >
          {cancelling ? tj.cancelling : tj.cancel}
        </Button>
      </div>
    </div>
  );
}
