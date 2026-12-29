import { useId } from "react";

import type { FrameRate, Time } from "@/bindings";
import { Button } from "@/components/ui/button";
import { NativeSelect } from "@/components/ui/native-select";
import { t } from "@/i18n";
import { describeError, logError } from "@/ipc/errors";
import { openDialog } from "@/lib/dialogs";
import { baseName } from "@/lib/fileName";
import { playheadStore } from "@/stores/playheadStore";

import { CoverSuggestions } from "./CoverSuggestions";
import { Field } from "./Field";
import {
  COVER_EXTENSIONS,
  COVER_KINDS,
  type CoverChoice,
  coverOfKind,
  customRange,
  type RangeChoice,
  rangeOf,
} from "./settings";
import { TimecodeField } from "./TimecodeField";

/**
 * Whole timeline, the timeline's in/out marks (offered only when there are marks) or a custom start
 * and end (export-extended.md §2), for video and audio. Switching to Custom starts at the playhead
 * and ends at the timeline end; Rust checks and clamps the values.
 */
export function RangeFields({
  range,
  duration,
  rate,
  inOut,
  onChange,
}: {
  range: RangeChoice;
  duration: Time;
  rate: FrameRate;
  /** The in/out marks' range, `null` when the timeline has none. */
  inOut: RangeChoice | null;
  onChange: (range: RangeChoice) => void;
}) {
  const ids = { kind: useId(), start: useId(), end: useId() };
  return (
    <div className="grid gap-3">
      <Field label={t.export.range} htmlFor={ids.kind}>
        <NativeSelect
          id={ids.kind}
          data-testid="export-range"
          value={range.kind}
          onChange={(e) =>
            onChange(
              e.target.value === "custom"
                ? customRange(playheadStore.getState().time, duration)
                : e.target.value === "inOut" && inOut
                  ? inOut
                  : { kind: "whole" },
            )
          }
        >
          <option value="whole">{t.export.ranges.whole}</option>
          {(inOut || range.kind === "inOut") && <option value="inOut">{t.export.ranges.inOut}</option>}
          <option value="custom">{t.export.ranges.custom}</option>
        </NativeSelect>
      </Field>
      {range.kind !== "whole" && (
        <div className="grid grid-cols-2 gap-3">
          <Field label={t.export.rangeStart} htmlFor={ids.start}>
            <TimecodeField
              id={ids.start}
              value={range.start}
              rate={rate}
              playheadLabel={t.export.setStartFromPlayhead}
              testId="export-range-start"
              onChange={(start) => onChange({ ...range, start })}
            />
          </Field>
          <Field label={t.export.rangeEnd} htmlFor={ids.end}>
            <TimecodeField
              id={ids.end}
              value={range.end}
              rate={rate}
              playheadLabel={t.export.setEndFromPlayhead}
              testId="export-range-end"
              onChange={(end) => onChange({ ...range, end })}
            />
          </Field>
        </div>
      )}
    </div>
  );
}

/**
 * The video's cover (export-extended.md §2): none, the frame at a time (the playhead by default, or
 * a suggested one from `range`) or an image file from the native picker. The hint says YouTube ignores it.
 */
export function CoverFields({
  cover,
  range,
  rate,
  onChange,
  onError,
}: {
  cover: CoverChoice;
  range: RangeChoice;
  rate: FrameRate;
  onChange: (cover: CoverChoice) => void;
  onError: (message: string) => void;
}) {
  const ids = { kind: useId(), time: useId(), image: useId() };

  const choose = async () => {
    try {
      const path = await openDialog({
        multiple: false,
        directory: false,
        title: t.export.chooseCoverTitle,
        filters: [{ name: t.export.coverImageFilter, extensions: [...COVER_EXTENSIONS] }],
      });
      if (path !== null) onChange({ kind: "image", path });
    } catch (error) {
      logError(error);
      onError(describeError(error));
    }
  };

  return (
    <div className="grid gap-3">
      <div className="grid grid-cols-2 gap-3">
        <Field label={t.export.cover} htmlFor={ids.kind}>
          <NativeSelect
            id={ids.kind}
            data-testid="export-cover"
            value={cover.kind}
            onChange={(e) =>
              onChange(
                coverOfKind(cover, e.target.value as CoverChoice["kind"], playheadStore.getState().time),
              )
            }
          >
            {COVER_KINDS.map((kind) => (
              <option key={kind} value={kind}>
                {t.export.covers[kind]}
              </option>
            ))}
          </NativeSelect>
        </Field>
        {cover.kind === "frame" && (
          <Field label={t.export.coverTime} htmlFor={ids.time}>
            <TimecodeField
              id={ids.time}
              value={cover.time}
              rate={rate}
              playheadLabel={t.export.setCoverFromPlayhead}
              onChange={(time) => onChange({ kind: "frame", time })}
            />
          </Field>
        )}
        {cover.kind === "image" && (
          <div className="grid gap-1.5">
            <span id={ids.image} className="text-xs text-muted-foreground">
              {t.export.coverImage}
            </span>
            <div className="flex min-w-0 items-center gap-2">
              <Button
                type="button"
                variant="outline"
                aria-describedby={ids.image}
                onClick={() => void choose()}
              >
                {t.export.chooseCover}
              </Button>
              <span className="min-w-0 truncate text-sm" title={cover.path || undefined}>
                {cover.path ? baseName(cover.path) : t.export.noCoverImage}
              </span>
            </div>
          </div>
        )}
      </div>
      {cover.kind === "frame" && (
        <CoverSuggestions
          range={rangeOf(range)}
          time={cover.time}
          rate={rate}
          onUse={(time) => onChange({ kind: "frame", time })}
        />
      )}
      {cover.kind !== "none" && <p className="text-xs text-muted-foreground">{t.export.coverHint}</p>}
    </div>
  );
}
