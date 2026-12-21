/**
 * The volume popover of a track header and of the master strip (F2.81, design `audio-basics.md`
 * §6.3): a button showing the volume ("100 %") that opens a slider with a number field and a dB
 * readout, on the inspector's volume scale (0–400 %, detent at 100 %). Dragging is one gesture;
 * a double-click on the button resets to 100 % as one commit. Hides the native preview while open,
 * since the popover may reach over it.
 */
import { type ReactNode, useState } from "react";

import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { SliderField } from "@/features/inspector/fields";
import {
  formatDecibels,
  formatVolume,
  MAX_VOLUME_PERCENT,
  parseVolume,
  volumeFromSlider,
  volumeToSlider,
} from "@/features/inspector/values";
import { usePreviewOccluder } from "@/features/preview/occlusion";
import { t } from "@/i18n";
import { beginGesture, type GestureSender } from "@/ipc/gesture";
import { cn } from "@/lib/utils";

/** A double-click: back to 100 % as one commit; nothing when it already is. */
export function resetVolume(gain: number, send: GestureSender<number>): void {
  if (gain !== 1) void beginGesture(send).commit(1);
}

export function VolumePopover({
  value,
  send,
  title,
  label,
  tip,
  testId,
  className,
  children,
  footer,
  side = "right",
}: {
  /** The linear gain, 0..=4. */
  value: number;
  send: GestureSender<number>;
  /** The popover's heading and the slider's label. */
  title: string;
  /** The button's accessible name. */
  label: string;
  tip: string;
  testId: string;
  className?: string;
  /** The button's content; the volume text when absent. */
  children?: ReactNode;
  /** Extra controls under the slider (the master's limiter switch). */
  footer?: ReactNode;
  side?: "top" | "right" | "bottom" | "left";
}) {
  const [open, setOpen] = useState(false);
  usePreviewOccluder(open);
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          variant="ghost"
          size="xs"
          aria-label={label}
          title={tip}
          data-testid={testId}
          className={cn("px-1 text-2xs text-muted-foreground tabular-nums", className)}
          onDoubleClick={() => resetVolume(value, send)}
        >
          {children ?? t.timeline.volumeValue(formatVolume(value))}
        </Button>
      </PopoverTrigger>
      <PopoverContent side={side} align="start" className="w-64 p-3" data-testid={`${testId}-popover`}>
        <SliderField
          label={title}
          value={value}
          min={0}
          max={MAX_VOLUME_PERCENT}
          toSlider={volumeToSlider}
          fromSlider={volumeFromSlider}
          format={formatVolume}
          parse={parseVolume}
          unit={t.inspector.units.percent}
          readout={formatDecibels(value)}
          resetValue={1}
          send={send}
          testId={`${testId}-field`}
        />
        {footer && <div className="mt-3 border-t pt-3">{footer}</div>}
      </PopoverContent>
    </Popover>
  );
}
