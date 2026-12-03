/**
 * Inspector → Clip (F2.92, F2.94): the selected clip's name, colour label and length. The length
 * field is left to the Duration section for images, colour cards and freeze frames. A link group
 * counts as one selected item; its first clip (the video member) is the one edited.
 */
import { useEffect, useRef, useState } from "react";

import { type ClipView, commands, type FrameRate } from "@/bindings";
import { Input } from "@/components/ui/input";
import { setClipColor, setClipDuration } from "@/features/timeline/editActions";
import { t } from "@/i18n";
import { CLIP_COLORS } from "@/lib/colors";
import { formatTimecode, parseDuration } from "@/lib/time";
import { cn } from "@/lib/utils";
import { run } from "@/stores/appStore";
import { useUiStore } from "@/stores/uiStore";

import { anyLocked, hasStillDuration, type SectionProps } from "./sections";

export function ClipSection({ targets, project }: SectionProps) {
  const [item] = targets;
  if (!item) return null;
  const { clip } = item;
  const locked = anyLocked(targets);
  return (
    <>
      {/* Remount on outside changes (undo/redo) so the fields show the model's values. */}
      <ClipNameField key={clip.name} clip={clip} disabled={locked} />
      <ClipColorField clip={clip} disabled={locked} />
      {!hasStillDuration(item) && (
        <ClipDurationField
          key={clip.duration}
          clip={clip}
          frameRate={project.settings.frameRate}
          disabled={locked}
        />
      )}
    </>
  );
}

function ClipNameField({ clip, disabled }: { clip: ClipView; disabled: boolean }) {
  const request = useUiStore((s) => s.renameClipRequest);
  const input = useRef<HTMLInputElement>(null);
  const [draft, setDraft] = useState(clip.name);

  // "Rename clip" from the context menu focuses the field instead of opening a dialog (F2.92).
  useEffect(() => {
    if (request > 0) input.current?.select();
  }, [request]);

  const commit = () => {
    const next = draft.trim();
    if (next && next !== clip.name) void run(commands.renameClip(clip.id, next));
    else setDraft(clip.name);
  };
  return (
    <label className="flex flex-col gap-1.5">
      <span className="text-xs text-muted-foreground">{t.inspector.clipName}</span>
      <Input
        ref={input}
        value={draft}
        disabled={disabled}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === "Enter") e.currentTarget.blur();
          if (e.key === "Escape") {
            setDraft(clip.name);
            e.currentTarget.blur();
          }
        }}
      />
    </label>
  );
}

function ClipColorField({ clip, disabled }: { clip: ClipView; disabled: boolean }) {
  return (
    <div className="flex flex-col gap-1.5">
      <span className="text-xs text-muted-foreground">{t.inspector.clipColor}</span>
      <div className="flex flex-wrap items-center gap-1.5">
        {CLIP_COLORS.map((color) => (
          <button
            key={color.id}
            type="button"
            aria-label={t.inspector.colorNames[color.id] ?? color.id}
            aria-pressed={clip.color === color.value}
            disabled={disabled}
            className={cn(
              "size-5 rounded-full border border-black/20",
              clip.color === color.value && "ring-2 ring-primary ring-offset-1 ring-offset-panel",
            )}
            style={{ backgroundColor: color.value }}
            onClick={() => void setClipColor(clip.id, color.value)}
          />
        ))}
        <button
          type="button"
          className="rounded-sm px-1.5 py-0.5 text-xs text-muted-foreground hover:bg-accent"
          disabled={disabled || clip.color === null}
          onClick={() => void setClipColor(clip.id, null)}
        >
          {t.inspector.noColor}
        </button>
      </div>
    </div>
  );
}

/** The clip's length, typed as timecode or seconds; Rust clamps it (F2.94). */
function ClipDurationField({
  clip,
  frameRate,
  disabled,
}: {
  clip: ClipView;
  frameRate: FrameRate;
  disabled: boolean;
}) {
  const [draft, setDraft] = useState(formatTimecode(clip.duration, frameRate));
  const commit = () => {
    const duration = parseDuration(draft, frameRate);
    if (duration !== null && duration !== clip.duration) void setClipDuration(clip.id, duration);
    else setDraft(formatTimecode(clip.duration, frameRate));
  };
  return (
    <label className="flex flex-col gap-1.5">
      <span className="text-xs text-muted-foreground">{t.inspector.clipDuration}</span>
      <Input
        value={draft}
        disabled={disabled}
        aria-invalid={parseDuration(draft, frameRate) === null}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === "Enter") e.currentTarget.blur();
          if (e.key === "Escape") {
            setDraft(formatTimecode(clip.duration, frameRate));
            e.currentTarget.blur();
          }
        }}
      />
    </label>
  );
}
