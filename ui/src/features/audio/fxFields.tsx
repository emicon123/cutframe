/**
 * The fields of an equaliser, a compressor and other groups of numbers, shared by the inspector
 * (clip effects) and the mixer (track strips). They edit a whole settings object: every change
 * sends it with one field replaced.
 */
import { NativeSelect } from "@/components/ui/native-select";
import { FieldGroup, SliderField, SwitchField } from "@/features/inspector/fields";
import type { Shared } from "@/features/inspector/sections";
import { t } from "@/i18n";
import { beginGesture, type GestureSender } from "@/ipc/gesture";

import {
  COMPRESSOR_FIELDS,
  COMPRESSOR_PRESET_IDS,
  COMPRESSOR_PRESETS,
  type CompressorSettings,
  DEFAULT_COMPRESSOR,
  EQ_BANDS,
  EQ_PRESET_IDS,
  EQ_PRESETS,
  type EqSettings,
  type FieldRange,
  formatSetting,
  LOUDNESS_TARGETS,
  type LoudnessTarget,
  LOW_CUT_RANGE,
  lowCutFromSlider,
  MAX_EQ_GAIN,
  parseSetting,
  presetOf,
} from "./audioFx";
import { useSoundJobStore } from "./soundJobs";

const tx = t.audioFx;

/** A list of choices as a small native select. */
export function ChoiceSelect<K extends string>({
  label,
  value,
  placeholder,
  options,
  names,
  disabled = false,
  onChange,
  testId,
}: {
  label: string;
  /** `null`: none of the options (shown as `placeholder`). */
  value: K | null;
  placeholder?: string;
  options: readonly K[];
  names: Readonly<Record<K, string>>;
  disabled?: boolean;
  onChange: (value: K) => void;
  testId?: string;
}) {
  return (
    <NativeSelect
      aria-label={label}
      className="h-7 px-2 text-xs"
      value={value ?? ""}
      disabled={disabled}
      data-testid={testId}
      onChange={(event) => {
        const chosen = options.find((option) => option === event.target.value);
        if (chosen) onChange(chosen);
      }}
    >
      {value === null && <option value="">{placeholder}</option>}
      {options.map((option) => (
        <option key={option} value={option}>
          {names[option]}
        </option>
      ))}
    </NativeSelect>
  );
}

export type SettingsProps<T> = {
  value: T;
  /** The edited clips have different settings: the fields say so, an edit makes them equal. */
  mixed?: boolean;
  disabled?: boolean;
  send: GestureSender<T>;
  testId: string;
};

/** One slider per field of a settings object. */
export function SettingSliders<K extends string>({
  fields,
  labels,
  value,
  mixed = false,
  disabled = false,
  send,
  testId,
}: SettingsProps<Record<K, number>> & {
  fields: readonly FieldRange<K>[];
  labels: Readonly<Record<K, string>>;
}) {
  return fields.map(({ id, min, max, step, unit }) => (
    <SliderField
      key={id}
      label={labels[id]}
      value={value[id]}
      mixed={mixed}
      disabled={disabled}
      min={min}
      max={max}
      step={step}
      format={formatSetting}
      parse={(text) => parseSetting(text, min, max)}
      unit={tx.units[unit]}
      send={(next, phase) => send({ ...value, [id]: next }, phase)}
      testId={`${testId}-${id}`}
    />
  ));
}

/** The equaliser: a preset, the low cut and five bands. */
export function EqualizerFields({ value, mixed = false, disabled, send, testId }: SettingsProps<EqSettings>) {
  return (
    <FieldGroup label={tx.equalizer}>
      <ChoiceSelect
        label={tx.equalizerPreset}
        value={mixed ? null : presetOf(EQ_PRESETS, value)}
        placeholder={mixed ? t.inspector.mixed : tx.custom}
        options={EQ_PRESET_IDS}
        names={tx.equalizerPresets}
        disabled={disabled}
        onChange={(preset) => void beginGesture(send).commit(EQ_PRESETS[preset])}
        testId={`${testId}-preset`}
      />
      <SliderField
        label={tx.lowCut}
        value={value.lowCut}
        mixed={mixed}
        disabled={disabled}
        min={0}
        max={LOW_CUT_RANGE[1]}
        step={10}
        fromSlider={lowCutFromSlider}
        format={formatSetting}
        parse={(text) => {
          const hz = parseSetting(text, 0, LOW_CUT_RANGE[1]);
          return hz === null ? null : lowCutFromSlider(hz);
        }}
        unit={tx.units.hz}
        resetValue={0}
        send={(lowCut, phase) => send({ ...value, lowCut }, phase)}
        testId={`${testId}-lowCut`}
      />
      {EQ_BANDS.map((band) => (
        <SliderField
          key={band}
          label={tx.bands[band]}
          value={value[band]}
          mixed={mixed}
          disabled={disabled}
          min={-MAX_EQ_GAIN}
          max={MAX_EQ_GAIN}
          step={0.5}
          format={formatSetting}
          parse={(text) => parseSetting(text, -MAX_EQ_GAIN, MAX_EQ_GAIN)}
          unit={tx.units.db}
          resetValue={0}
          send={(gain, phase) => send({ ...value, [band]: gain }, phase)}
          testId={`${testId}-${band}`}
        />
      ))}
    </FieldGroup>
  );
}

/** The compressor: on/off, a preset and its numbers. */
export function CompressorFields({
  enabled,
  value,
  mixed = false,
  disabled = false,
  send,
  testId,
}: Omit<SettingsProps<CompressorSettings>, "send"> & {
  enabled: Shared<boolean>;
  send: GestureSender<CompressorSettings | null>;
}) {
  return (
    <SwitchField
      label={tx.compressor}
      enabled={enabled}
      disabled={disabled}
      onChange={(on) => void beginGesture(send).commit(on ? DEFAULT_COMPRESSOR : null)}
      testId={`${testId}-on`}
    >
      <ChoiceSelect
        label={tx.compressorPreset}
        value={mixed ? null : presetOf(COMPRESSOR_PRESETS, value)}
        placeholder={mixed ? t.inspector.mixed : tx.custom}
        options={COMPRESSOR_PRESET_IDS}
        names={tx.compressorPresets}
        disabled={disabled}
        onChange={(preset) => void beginGesture(send).commit(COMPRESSOR_PRESETS[preset])}
        testId={`${testId}-preset`}
      />
      <SettingSliders
        fields={COMPRESSOR_FIELDS}
        labels={tx.compressorFields}
        value={value}
        mixed={mixed}
        disabled={disabled}
        send={send}
        testId={testId}
      />
    </SwitchField>
  );
}

const TARGET_NAMES = Object.fromEntries(
  LOUDNESS_TARGETS.map((target) => [String(target), tx.targets[target]]),
);
const TARGET_IDS = LOUDNESS_TARGETS.map(String);

/** The loudness target; one choice for every place that normalises. */
export function LoudnessTargetSelect({ testId }: { testId: string }) {
  const target = useSoundJobStore((s) => s.target);
  const setTarget = (next: LoudnessTarget | undefined) => {
    if (next !== undefined) useSoundJobStore.setState({ target: next });
  };
  return (
    <ChoiceSelect
      label={tx.target}
      value={String(target)}
      options={TARGET_IDS}
      names={TARGET_NAMES}
      onChange={(id) => setTarget(LOUDNESS_TARGETS.find((each) => String(each) === id))}
      testId={testId}
    />
  );
}
