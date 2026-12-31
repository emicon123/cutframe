/**
 * The *Auto* tab of the left panel (F4.12, F4.13; design `auto-highlights-edit.md` §8): finds the
 * best parts of a long clip, or cuts selected media to a song. Not a dialog, so the preview and the
 * timeline stay in use during the review.
 */
import type { ReactNode } from "react";

import { Button } from "@/components/ui/button";
import { t } from "@/i18n";
import { cn } from "@/lib/utils";
import { type AutoMode, useUiStore } from "@/stores/uiStore";

import { AutoEditView } from "./AutoEditView";
import { HighlightsView } from "./HighlightsView";

const MODES: readonly AutoMode[] = ["highlights", "edit"];

export function AutoPanel({ tabs }: { tabs?: ReactNode }) {
  const mode = useUiStore((s) => s.autoMode);
  const setMode = useUiStore((s) => s.setAutoMode);
  return (
    <section className="flex h-full flex-col bg-panel" aria-label={t.auto.title}>
      <header className="flex min-h-9 shrink-0 items-center border-b px-2 py-0.5">
        {tabs ?? <h2 className="font-semibold">{t.auto.title}</h2>}
      </header>
      <div role="group" aria-label={t.auto.modes.label} className="flex shrink-0 gap-1 border-b px-3 py-2">
        {MODES.map((each) => (
          <Button
            key={each}
            size="xs"
            variant="ghost"
            className={cn(
              "h-auto min-h-6 min-w-0 flex-1 py-0.5 whitespace-normal",
              mode === each && "active-soft",
            )}
            aria-pressed={mode === each}
            data-testid={`auto-mode-${each}`}
            onClick={() => setMode(each)}
          >
            {t.auto.modes[each]}
          </Button>
        ))}
      </div>
      {mode === "highlights" ? <HighlightsView /> : <AutoEditView />}
    </section>
  );
}
