/**
 * The left panel: the media bin, the effect library, the captions panel and *Auto* as tabs
 * (design `effects.md` §7, `captions.md` §2, `auto-highlights-edit.md` §8). `<Activity>` keeps the hidden tab's state (search, scroll)
 * while the other one shows.
 */
import { Activity } from "react";

import { AutoPanel } from "@/features/auto/AutoPanel";
import { CaptionsPanel } from "@/features/captions/CaptionsPanel";
import { LibraryPanel } from "@/features/library/LibraryPanel";
import { MediaBin } from "@/features/media-bin/MediaBin";
import { t } from "@/i18n";
import { cn } from "@/lib/utils";
import { type LeftTab, useUiStore } from "@/stores/uiStore";

const TABS: readonly LeftTab[] = ["media", "library", "captions", "auto"];

export function LeftPanel() {
  const tab = useUiStore((s) => s.leftTab);
  const tabs = <LeftPanelTabs current={tab} />;
  return (
    <>
      <Activity mode={tab === "media" ? "visible" : "hidden"}>
        <MediaBin tabs={tabs} />
      </Activity>
      <Activity mode={tab === "library" ? "visible" : "hidden"}>
        <LibraryPanel tabs={tabs} />
      </Activity>
      <Activity mode={tab === "captions" ? "visible" : "hidden"}>
        <CaptionsPanel tabs={tabs} />
      </Activity>
      <Activity mode={tab === "auto" ? "visible" : "hidden"}>
        <AutoPanel tabs={tabs} />
      </Activity>
    </>
  );
}

function LeftPanelTabs({ current }: { current: LeftTab }) {
  const setTab = useUiStore((s) => s.setLeftTab);
  return (
    <div role="tablist" aria-label={t.leftPanel.tabs} className="flex items-center gap-1">
      {TABS.map((tab) => (
        <button
          key={tab}
          type="button"
          role="tab"
          aria-selected={tab === current}
          data-testid={`left-panel-${tab}`}
          className={cn(
            "rounded-md px-2 py-0.5 font-semibold text-muted-foreground hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none",
            tab === current && "bg-accent text-foreground",
          )}
          onClick={() => setTab(tab)}
        >
          {t.leftPanel[tab]}
        </button>
      ))}
    </div>
  );
}
