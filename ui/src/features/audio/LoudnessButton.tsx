/**
 * The loudness readout in the timeline toolbar (design `audio-polish.md` §6.2): short-term
 * loudness while playing, the last play's integrated loudness after Stop (dimmed), "— LUFS" before
 * any audio. The text is written straight to the DOM, so playback never re-renders it. A click
 * opens the loudness popover.
 */
import { useState } from "react";

import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { usePreviewOccluder } from "@/features/preview/occlusion";
import { t } from "@/i18n";
import { playheadStore } from "@/stores/playheadStore";

import { buttonValue, formatLufs, useLoudnessStore } from "./loudness";
import { LoudnessPanel } from "./LoudnessPanel";

/** A ref callback that keeps the button's text in step with the live reading and the transport. */
function bindReadout(element: HTMLElement | null) {
  if (!element) return;
  const update = () => {
    const playing = playheadStore.getState().state === "playing";
    const { live } = useLoudnessStore.getState();
    element.textContent = formatLufs(buttonValue(live, playing));
    element.dataset.dim = !playing && live !== null ? "true" : "false";
  };
  update();
  const stops = [
    useLoudnessStore.subscribe((s, previous) => {
      if (s.live !== previous.live) update();
    }),
    playheadStore.subscribe((s, previous) => {
      if (s.state !== previous.state) update();
    }),
  ];
  return () => {
    for (const stop of stops) stop();
  };
}

/** The toolbar button that opens the loudness popover. */
export function LoudnessButton() {
  const [open, setOpen] = useState(false);
  usePreviewOccluder(open);
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          variant="ghost"
          size="xs"
          aria-label={t.loudness.title}
          title={t.loudness.buttonTip}
          data-testid="loudness-button"
          className="w-24 justify-end px-1.5 text-xs tabular-nums"
        >
          <span ref={bindReadout} className="data-[dim=true]:text-muted-foreground" />
        </Button>
      </PopoverTrigger>
      <PopoverContent side="top" align="end" className="w-72 p-3" data-testid="loudness-popover">
        <LoudnessPanel />
      </PopoverContent>
    </Popover>
  );
}
