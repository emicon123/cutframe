/**
 * Pure logic of the inspector's Animation section (F2.48–F2.52, design `effects.md` §4.6, §7):
 * which packages fill a slot, what a clip's slot holds, whether its duration is editable and
 * whether in + out overflow the clip. No React and no IPC, so it is testable without a window.
 */
import type { AnimationSlot, ClipAnimations_Serialize, EffectInfo_Serialize, Time } from "@/bindings";
import { localized } from "@/features/library/effects";
import type { Locale } from "@/i18n";

/** The three slots, in display order. */
export const ANIMATION_SLOTS: readonly AnimationSlot[] = ["in", "out", "combo"];

/**
 * The animation packages that fill `slot`, in the UI language's name order. Text reveals
 * (`textOnly`, F2.20) only when `allowTextOnly`: every selected clip is a title or caption.
 */
export function animationOptions(
  effects: readonly EffectInfo_Serialize[],
  slot: AnimationSlot,
  locale: Locale,
  allowTextOnly = true,
): EffectInfo_Serialize[] {
  return effects
    .filter(
      (effect) =>
        effect.kind === "animation" && effect.slots.includes(slot) && (allowTextOnly || !effect.textOnly),
    )
    .sort((a, b) => localized(a.name, locale).localeCompare(localized(b.name, locale)));
}

/** The effect id in `slot`, or `null` when the clip has none (or the package is missing). */
export function animationEffectId(
  animations: ClipAnimations_Serialize | undefined,
  slot: AnimationSlot,
): string | null {
  return animations?.[slot]?.effect.id ?? null;
}

/** The duration of `slot`, or `0` when it is not set. */
export function animationDuration(
  animations: ClipAnimations_Serialize | undefined,
  slot: AnimationSlot,
): Time {
  return animations?.[slot]?.duration ?? 0;
}

/**
 * Whether the slot's duration can be edited: `in` and `out` always, a `combo` only when its
 * package loops. A non-looping combo runs for the whole clip, so its stored duration is unused
 * (design §4.6).
 */
export function animationDurationEditable(effect: EffectInfo_Serialize | null, slot: AnimationSlot): boolean {
  return slot !== "combo" || (effect?.looping ?? false);
}

/**
 * Whether the in and out windows are longer than the clip and therefore scaled down to fit
 * (design §4.6). A lone window longer than the clip scales too.
 */
export function animationWindowsScaled(
  animations: ClipAnimations_Serialize | undefined,
  clipDuration: Time,
): boolean {
  const total = (animations?.in?.duration ?? 0) + (animations?.out?.duration ?? 0);
  return total > clipDuration;
}
