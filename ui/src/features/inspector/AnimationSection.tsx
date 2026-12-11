/**
 * Inspector → Animation (F2.48–F2.52, design `effects.md` §4.6, §7): the clip's in, out and combo
 * motion presets. Each slot picks an installed animation package and, for in/out and a looping
 * combo, its duration. A combo covers the whole clip, so setting one replaces in and out (Rust
 * clears them in the same undo step); a clip shorter than in + out scales both to fit (Rust
 * evaluates the windows, the note only explains it).
 */
import { X } from "lucide-react";
import { useEffect, useId } from "react";
import { useShallow } from "zustand/react/shallow";

import { commands, type AnimationSlot, type ClipId, type EffectInfo_Serialize, type Time } from "@/bindings";
import { Button } from "@/components/ui/button";
import { NativeSelect } from "@/components/ui/native-select";
import { localized } from "@/features/library/effects";
import { useLibraryStore } from "@/features/library/libraryStore";
import { locale, t } from "@/i18n";
import { frameDuration } from "@/lib/time";
import { run } from "@/stores/appStore";

import {
  animationDuration,
  animationDurationEditable,
  animationEffectId,
  animationOptions,
  ANIMATION_SLOTS,
  animationWindowsScaled,
} from "./clipAnimation";
import { NumberField } from "./fields";
import { anyLocked, type InspectorItem, isText, type SectionProps, shared } from "./sections";
import { formatDurationSeconds, parseDuration } from "./values";

export function AnimationSection({ targets, project }: SectionProps) {
  const { effects, load } = useLibraryStore(
    useShallow((state) => ({ effects: state.effects, load: state.load })),
  );
  useEffect(() => {
    void load();
  }, [load]);

  const ids = targets.map((item) => item.clip.id);
  const disabled = anyLocked(targets);
  const frame = frameDuration(project.settings.frameRate);
  const scaled = targets.some((item) => animationWindowsScaled(item.clip.animations, item.clip.duration));
  // Text reveals (F2.20) are offered only when every selected clip is a title or caption.
  const allText = targets.every(isText);

  return (
    <>
      {ANIMATION_SLOTS.map((slot) => (
        <AnimationRow
          key={slot}
          slot={slot}
          targets={targets}
          effects={effects ?? []}
          ids={ids}
          frame={frame}
          disabled={disabled}
          allText={allText}
        />
      ))}
      {scaled && <p className="text-xs text-muted-foreground">{t.inspector.animation.scaled}</p>}
      <p className="text-xs text-muted-foreground">{t.inspector.animation.hint}</p>
    </>
  );
}

type AnimationRowProps = {
  slot: AnimationSlot;
  targets: readonly InspectorItem[];
  effects: readonly EffectInfo_Serialize[];
  ids: readonly ClipId[];
  frame: Time;
  disabled: boolean;
  allText: boolean;
};

function AnimationRow({ slot, targets, effects, ids, frame, disabled, allText }: AnimationRowProps) {
  const id = useId();
  const effect = shared(targets, (item) => animationEffectId(item.clip.animations, slot), null);
  const duration = shared(targets, (item) => animationDuration(item.clip.animations, slot), 0);
  const options = animationOptions(effects, slot, locale, allText);
  const selected = effect.mixed ? "" : (effect.value ?? "");
  const known = selected === "" || options.some((option) => option.id === selected);
  const current = options.find((option) => option.id === selected) ?? null;
  const editable = animationDurationEditable(current, slot);
  const name = t.inspector.animation.slots[slot];

  const change = (value: string) => {
    void run(commands.setClipAnimation([...ids], slot, value === "" ? null : value, null));
  };

  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex items-center justify-between gap-2">
        <label htmlFor={id} className="text-xs text-muted-foreground">
          {name}
        </label>
        {selected !== "" && (
          <Button
            variant="ghost"
            size="icon-xs"
            aria-label={t.inspector.animation.clear(name)}
            title={t.inspector.animation.clear(name)}
            disabled={disabled}
            onClick={() => change("")}
          >
            <X aria-hidden />
          </Button>
        )}
      </div>
      <div className="flex items-center gap-2">
        <NativeSelect
          id={id}
          aria-label={name}
          className="h-7 min-w-0 flex-1 text-xs"
          value={selected}
          disabled={disabled}
          onChange={(event) => change(event.target.value)}
        >
          <option value="">{effect.mixed ? t.inspector.mixed : t.inspector.animation.none}</option>
          {!known && <option value={selected}>{selected}</option>}
          {options.map((option) => (
            <option key={option.id} value={option.id}>
              {localized(option.name, locale)}
            </option>
          ))}
        </NativeSelect>
        {selected !== "" && editable && (
          <NumberField
            aria-label={t.inspector.animation.duration(name)}
            className="w-20"
            value={duration.value}
            mixed={duration.mixed}
            disabled={disabled}
            format={formatDurationSeconds}
            parse={(text) => parseDuration(text, frame)}
            unit={t.inspector.units.seconds}
            testId={`animation-${slot}-duration`}
            onCommit={(value) => void run(commands.setClipAnimationDuration([...ids], slot, value, "commit"))}
          />
        )}
      </div>
      {selected !== "" && !editable && (
        <p className="text-xs text-muted-foreground">{t.inspector.animation.wholeClip}</p>
      )}
    </div>
  );
}
