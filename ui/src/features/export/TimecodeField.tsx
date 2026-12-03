import { LocateFixed } from "lucide-react";
import { useState } from "react";

import type { FrameRate, Time } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { t } from "@/i18n";
import { formatTimecode, parseTimecode } from "@/lib/time";
import { playheadStore } from "@/stores/playheadStore";

type Props = {
  id: string;
  value: Time;
  /** The project rate: timecodes count frames as the timeline ruler does. */
  rate: FrameRate;
  onChange: (time: Time) => void;
  /** Accessible name of the Set from playhead button. */
  playheadLabel: string;
  /** `data-testid` of the input (e2e specs). */
  testId?: string;
};

/**
 * A timecode field with a *Set from playhead* button. The text the user types stays as typed while
 * the field has focus; every readable value goes to `onChange` at once, and leaving the field shows
 * the value again (so unreadable text falls back to the last good time).
 */
export function TimecodeField({ id, value, rate, onChange, playheadLabel, testId }: Props) {
  const [draft, setDraft] = useState<string | null>(null);
  const [shownValue, setShownValue] = useState(value);
  // A new value from outside (the playhead button) replaces a draft that meant something else.
  if (shownValue !== value) {
    setShownValue(value);
    if (draft !== null && parseTimecode(draft, rate) !== value) setDraft(null);
  }
  const invalid = draft !== null && parseTimecode(draft, rate) === null;

  return (
    <div className="flex gap-1.5">
      <Input
        id={id}
        data-testid={testId}
        value={draft ?? formatTimecode(value, rate)}
        inputMode="numeric"
        spellCheck={false}
        title={t.export.timecodeHint}
        className="tabular-nums"
        aria-invalid={invalid || undefined}
        onChange={(e) => {
          setDraft(e.target.value);
          const parsed = parseTimecode(e.target.value, rate);
          if (parsed !== null) onChange(parsed);
        }}
        onBlur={() => setDraft(null)}
      />
      <Button
        type="button"
        variant="outline"
        size="icon"
        aria-label={playheadLabel}
        title={t.export.setFromPlayhead}
        onClick={() => {
          setDraft(null);
          onChange(playheadStore.getState().time);
        }}
      >
        <LocateFixed aria-hidden />
      </Button>
    </div>
  );
}
