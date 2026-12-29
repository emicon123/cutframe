import { Sparkles } from "lucide-react";
import { useEffect } from "react";

import type { ExportRange, FrameRate, Time } from "@/bindings";
import { Button } from "@/components/ui/button";
import { t } from "@/i18n";
import { coverSuggestionUrl } from "@/ipc/media";
import { formatTimecode } from "@/lib/time";
import { cn } from "@/lib/utils";

import { startCoverSuggestionSync, suggestCovers, useCoverSuggestionStore } from "./coverSuggestions";

const tc = t.export.coverSuggestions;

/**
 * "Suggest frames" under the cover's frame time: up to three good frames of the exported range, each
 * a picture that puts its time into the cover.
 */
export function CoverSuggestions({
  range,
  time,
  rate,
  onUse,
}: {
  range: ExportRange | null;
  /** The cover's frame time now. */
  time: Time;
  rate: FrameRate;
  onUse: (time: Time) => void;
}) {
  const { search, found, error } = useCoverSuggestionStore();
  useEffect(startCoverSuggestionSync, []);

  return (
    <div className="grid gap-2" data-testid="export-cover-suggestions">
      <div className="flex items-center gap-2">
        <Button
          type="button"
          variant="outline"
          size="sm"
          title={tc.hint}
          disabled={search !== null}
          data-testid="export-suggest-covers"
          onClick={() => void suggestCovers(range)}
        >
          <Sparkles aria-hidden />
          {tc.suggest}
        </Button>
        <span role="status" className="text-xs text-muted-foreground tabular-nums">
          {search
            ? tc.searching(Math.round((search.progress ?? 0) * 100))
            : found?.covers.length === 0
              ? tc.none
              : null}
        </span>
      </div>
      {error !== null && (
        <p role="alert" className="text-xs text-destructive">
          {tc.failed(error)}
        </p>
      )}
      {found !== null && found.covers.length > 0 && (
        <ul className={cn("grid grid-cols-3 gap-2", search && "opacity-60")}>
          {found.covers.map((cover, index) => {
            const chosen = cover.time === time;
            const at = formatTimecode(cover.time, rate);
            return (
              <li key={cover.time}>
                <button
                  type="button"
                  aria-pressed={chosen}
                  aria-label={tc.useFrame(at)}
                  data-testid="export-cover-suggestion"
                  className={cn(
                    "grid w-full gap-1 rounded-md border-2 p-1 text-xs hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none",
                    chosen ? "border-primary" : "border-transparent",
                  )}
                  onClick={() => onUse(cover.time)}
                >
                  <img
                    src={coverSuggestionUrl(found.job, index)}
                    alt=""
                    draggable={false}
                    className="h-24 w-full rounded-sm bg-black object-contain"
                  />
                  <span className="flex justify-between gap-1">
                    <span className="text-muted-foreground tabular-nums">{at}</span>
                    <span className={cn("font-medium", chosen && "text-primary")}>
                      {chosen ? tc.used : tc.use}
                    </span>
                  </span>
                </button>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
