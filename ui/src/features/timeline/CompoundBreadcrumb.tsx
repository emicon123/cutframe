/**
 * The way back out of a compound clip (F2.90, design `compound-group-speed-curves.md` §4.2): "Main
 * timeline › Intro › Title", above the tracks while a compound is open. Every level opens on click.
 */
import { ChevronRight, Layers } from "lucide-react";
import { Fragment } from "react";

import { Button } from "@/components/ui/button";
import { t } from "@/i18n";
import { cn } from "@/lib/utils";
import { openCompoundsOf, openTimeline } from "@/stores/openTimeline";
import { useProjectStore } from "@/stores/projectStore";
import { useUiStore } from "@/stores/uiStore";

export function CompoundBreadcrumb() {
  const crumbs = useProjectStore((s) => openCompoundsOf(s.state));
  // Leaving pauses playback, which would spoil a voiceover take.
  const recording = useUiStore((s) => s.recording);
  if (crumbs.length === 0) return null;
  const levels = [{ clip: null, name: t.timeline.compound.main }, ...crumbs];
  return (
    <nav
      aria-label={t.timeline.compound.breadcrumb}
      className="flex h-8 shrink-0 items-center gap-0.5 border-b bg-clip-compound/25 px-2"
      data-testid="compound-breadcrumb"
    >
      <Layers className="mx-1 size-3.5 shrink-0 text-muted-foreground" aria-hidden />
      {levels.map((level, depth) => {
        const current = depth === levels.length - 1;
        return (
          <Fragment key={level.clip ?? "main"}>
            {depth > 0 && <ChevronRight className="size-3.5 shrink-0 text-muted-foreground" aria-hidden />}
            <Button
              variant="ghost"
              size="xs"
              className={cn("max-w-60 min-w-0", current ? "font-semibold" : "text-muted-foreground")}
              aria-current={current ? "location" : undefined}
              title={level.name}
              disabled={recording}
              data-testid={`compound-level-${depth}`}
              onClick={() => void openTimeline(crumbs.slice(0, depth).map((crumb) => crumb.clip))}
            >
              <span className="truncate">{level.name}</span>
            </Button>
          </Fragment>
        );
      })}
    </nav>
  );
}
