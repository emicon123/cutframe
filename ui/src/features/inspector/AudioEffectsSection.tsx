/**
 * Inspector → Audio effects (F3.13–F3.19, design `pro-audio.md` §6.1): normalising to a loudness
 * target, noise reduction, voice enhancement, voice effects and pitch, the equaliser and the
 * compressor of the selected clips.
 */
import type { PropertyValue, VoiceEffectKind } from "@/bindings";
import {
  type ClipFx,
  compressorOf,
  DEFAULT_VOICE_AMOUNT,
  formatSetting,
  fxOf,
  MAX_PITCH,
  parseSetting,
  VOICE_EFFECTS,
} from "@/features/audio/audioFx";
import {
  ChoiceSelect,
  CompressorFields,
  EqualizerFields,
  LoudnessTargetSelect,
} from "@/features/audio/fxFields";
import { SoundJobButton } from "@/features/audio/SoundJobButton";
import { useSoundJobStore } from "@/features/audio/soundJobs";
import { t } from "@/i18n";
import { beginGesture, type GestureSender } from "@/ipc/gesture";

import { propertySender } from "./animation";
import { FieldGroup, ScaledSlider, SliderField } from "./fields";
import { anyLocked, type InspectorItem, type SectionProps, type Shared } from "./sections";

const tx = t.audioFx;
const PERCENT = { scale: 100, digits: 0, range: [0, 1] } as const;
const EFFECT_CHOICES = ["none", ...VOICE_EFFECTS] as const;

/** One part of the clips' effects; objects are compared by their contents. */
function sharedFx<T>(targets: readonly InspectorItem[], pick: (fx: ClipFx) => T): Shared<T> {
  const values = targets.map((item) => pick(fxOf(item.clip.audio)));
  const value = values[0] ?? pick(fxOf(null));
  const text = JSON.stringify(value);
  return { value, mixed: values.some((other) => JSON.stringify(other) !== text) };
}

export function AudioEffectsSection({ targets }: SectionProps) {
  const disabled = anyLocked(targets);
  const clips = targets.map((item) => item.clip.id);
  const target = useSoundJobStore((s) => s.target);
  const send = propertySender(targets);
  const sender =
    <T,>(property: (value: T) => PropertyValue): GestureSender<T> =>
    (value, phase) =>
      send(property(value), phase);

  const denoise = sharedFx(targets, (fx) => fx.denoise);
  const unlearned = targets.filter((item) => !fxOf(item.clip.audio).noiseLearned).length;
  const enhance = sharedFx(targets, (fx) => fx.enhance);
  const pitch = sharedFx(targets, (fx) => fx.pitch);
  const effect = sharedFx<VoiceEffectKind | "none">(targets, (fx) => fx.voice?.kind ?? "none");
  const amount = sharedFx(targets, (fx) => fx.voice?.amount ?? DEFAULT_VOICE_AMOUNT);
  const equalizer = sharedFx(targets, (fx) => fx.equalizer);
  const compressor = sharedFx(targets, (fx) => fx.compressor);
  const compressed = sharedFx(targets, (fx) => fx.compressor !== null);

  const sendVoice = sender<{ kind: VoiceEffectKind; amount: number } | null>((value) => ({
    property: "voiceEffect",
    value,
  }));
  const kind = effect.value;

  return (
    <>
      <FieldGroup label={tx.loudness}>
        <LoudnessTargetSelect testId="clip-loudness-target" />
        <SoundJobButton
          request={{ kind: "clips", clips, target }}
          disabled={disabled}
          testId="normalize-clips"
        >
          {tx.normalizeClips(clips.length)}
        </SoundJobButton>
      </FieldGroup>
      <FieldGroup label={tx.noise}>
        <SoundJobButton request={{ kind: "noise", clips }} disabled={disabled} testId="reduce-noise">
          {unlearned === 0 ? tx.learnNoiseAgain : tx.reduceNoise}
        </SoundJobButton>
        {unlearned < targets.length ? (
          <ScaledSlider
            label={tx.denoise}
            value={denoise}
            disabled={disabled}
            scaled={PERCENT}
            unit={t.inspector.units.percent}
            send={sender((value) => ({ property: "denoise", value }))}
            testId="fx-denoise"
          />
        ) : (
          <p className="text-xs text-muted-foreground">{tx.noiseHint}</p>
        )}
      </FieldGroup>
      <ScaledSlider
        label={tx.enhance}
        value={enhance}
        disabled={disabled}
        scaled={PERCENT}
        unit={t.inspector.units.percent}
        send={sender((value) => ({ property: "enhance", value }))}
        testId="fx-enhance"
      />
      <FieldGroup label={tx.voiceEffect}>
        <ChoiceSelect
          label={tx.voiceEffect}
          value={effect.mixed ? null : kind}
          placeholder={t.inspector.mixed}
          options={EFFECT_CHOICES}
          names={tx.voiceEffects}
          disabled={disabled}
          onChange={(next) =>
            void beginGesture(sendVoice).commit(next === "none" ? null : { kind: next, amount: amount.value })
          }
          testId="fx-voice"
        />
        {!effect.mixed && kind !== "none" && (
          <ScaledSlider
            label={tx.voiceAmount}
            value={amount}
            disabled={disabled}
            scaled={PERCENT}
            unit={t.inspector.units.percent}
            send={(value, phase) => sendVoice({ kind, amount: value }, phase)}
            testId="fx-voice-amount"
          />
        )}
      </FieldGroup>
      <SliderField
        label={tx.pitch}
        value={pitch.value}
        mixed={pitch.mixed}
        disabled={disabled}
        min={-MAX_PITCH}
        max={MAX_PITCH}
        format={formatSetting}
        parse={(text) => parseSetting(text, -MAX_PITCH, MAX_PITCH)}
        unit={tx.units.semitones}
        resetValue={0}
        send={sender((value) => ({ property: "pitch", value }))}
        testId="fx-pitch"
      />
      <EqualizerFields
        value={equalizer.value}
        mixed={equalizer.mixed}
        disabled={disabled}
        send={sender((value) => ({ property: "equalizer", value }))}
        testId="fx-eq"
      />
      <CompressorFields
        enabled={compressed}
        value={compressorOf(compressor.value)}
        mixed={compressor.mixed}
        disabled={disabled}
        send={sender((value) => ({ property: "compressor", value }))}
        testId="fx-compressor"
      />
    </>
  );
}
