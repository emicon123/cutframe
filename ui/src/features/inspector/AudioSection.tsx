/**
 * Inspector → Audio (F1.77, F1.78, F2.83): volume in percent with a dB readout, pan (L100 … C …
 * R100), the channel mode (stereo, left only, … ; design `audio-polish.md` §6.4), fade in and
 * fade out with their shapes (F3.22).
 */
import { use } from "react";

import { type ChannelMode, commands, type EditPhase, type FadeCurve, type Time } from "@/bindings";
import { NativeSelect } from "@/components/ui/native-select";
import { FADE_CURVES } from "@/features/audio/audioFx";
import { ChoiceSelect } from "@/features/audio/fxFields";
import { t } from "@/i18n";
import { frameDuration } from "@/lib/time";
import { run } from "@/stores/appStore";

import {
  AnimationContext,
  displayVolume,
  KeyframeButton,
  propertySender,
  useKeyframeToggle,
} from "./animation";
import { FieldGroup, ResetButton, SliderField } from "./fields";
import { anyLocked, type InspectorItem, type SectionProps, shared } from "./sections";
import {
  fadeLimit,
  formatDecibels,
  formatFade,
  formatPan,
  formatVolume,
  MAX_VOLUME_PERCENT,
  panFromSlider,
  panToSlider,
  parseFade,
  parsePan,
  parseVolume,
  volumeFromSlider,
  volumeToSlider,
} from "./values";

/** The channel modes in the order the select lists them. */
export const CHANNEL_MODES: readonly ChannelMode[] = ["stereo", "left", "right", "mono", "swap"];

/** A clip whose media has a one-channel audio stream: its channel mode changes nothing. */
const isOneChannel = (item: InspectorItem): boolean => item.media?.audio?.channels === 1;

/** Whether the Channels select shows: hidden when every clip's media is one-channel. */
export const showsChannels = (items: readonly InspectorItem[]): boolean => !items.every(isOneChannel);

export function AudioSection({ targets, project }: SectionProps) {
  // Properties are per clip: Rust does not expand links here, and the selection already holds
  // whole link groups. Clips without sound are not targets.
  const disabled = anyLocked(targets);
  const frame = frameDuration(project.settings.frameRate);
  // A keyframed volume shows its value at the playhead (task 0520).
  const { values } = use(AnimationContext);
  const volumeKeys = useKeyframeToggle(targets, "volume");
  const send = propertySender(targets);

  const volume = shared(targets, (item) => displayVolume(item.clip, values.get(item.clip.id)), 1);
  const pan = shared(targets, (item) => item.clip.audio?.pan ?? 0, 0);
  const channels = shared<ChannelMode>(targets, (item) => item.clip.audio?.channels ?? "stereo", "stereo");
  const ids = targets.map((item) => item.clip.id);
  const setChannels = (value: ChannelMode) =>
    void run(commands.setClipProperty(ids, { property: "channels", value }, null, "commit"));
  const resetChannels = () => void run(commands.resetClipProperties(ids, ["channels"]));
  const fadeIn = shared(targets, (item) => item.clip.audio?.fadeIn ?? 0, 0);
  const fadeOut = shared(targets, (item) => item.clip.audio?.fadeOut ?? 0, 0);
  const fadeInCurve = shared<FadeCurve>(targets, (i) => i.clip.audio?.fadeInCurve ?? "linear", "linear");
  const fadeOutCurve = shared<FadeCurve>(targets, (i) => i.clip.audio?.fadeOutCurve ?? "linear", "linear");
  // Display only: the slider ends where the longest clip runs out of room; Rust clamps each clip.
  const fadeInMax = Math.max(...targets.map((i) => fadeLimit(i.clip.duration, i.clip.audio?.fadeOut ?? 0)));
  const fadeOutMax = Math.max(...targets.map((i) => fadeLimit(i.clip.duration, i.clip.audio?.fadeIn ?? 0)));

  const sendVolume = (gain: number, phase: EditPhase) => send({ property: "volume", value: gain }, phase);
  const sendPan = (value: number, phase: EditPhase) => send({ property: "pan", value }, phase);
  const sendFadeIn = (fade: Time, phase: EditPhase) =>
    send({ property: "fadeIn", value: Math.round(fade) }, phase);
  const sendFadeOut = (fade: Time, phase: EditPhase) =>
    send({ property: "fadeOut", value: Math.round(fade) }, phase);

  return (
    <>
      <SliderField
        label={t.inspector.audio.volume}
        value={volume.value}
        mixed={volume.mixed}
        disabled={disabled || volumeKeys.outside}
        min={0}
        max={MAX_VOLUME_PERCENT}
        toSlider={volumeToSlider}
        fromSlider={volumeFromSlider}
        format={formatVolume}
        parse={parseVolume}
        unit={t.inspector.units.percent}
        readout={volume.mixed ? t.inspector.mixed : formatDecibels(volume.value)}
        actions={
          <KeyframeButton
            items={targets}
            property="volume"
            label={t.inspector.audio.volume}
            disabled={disabled}
          />
        }
        send={sendVolume}
      />
      <SliderField
        label={t.inspector.audio.pan}
        value={pan.value}
        mixed={pan.mixed}
        disabled={disabled}
        min={-100}
        max={100}
        toSlider={panToSlider}
        fromSlider={panFromSlider}
        format={formatPan}
        parse={parsePan}
        unit=""
        resetValue={0}
        send={sendPan}
        testId="inspector-pan"
      />
      {showsChannels(targets) && (
        <FieldGroup
          label={t.inspector.audio.channels}
          actions={
            <ResetButton
              label={t.inspector.audio.resetChannels}
              disabled={disabled || (!channels.mixed && channels.value === "stereo")}
              onClick={resetChannels}
            />
          }
        >
          <NativeSelect
            aria-label={t.inspector.audio.channels}
            className="h-7 text-xs"
            value={channels.mixed ? "" : channels.value}
            disabled={disabled}
            data-testid="inspector-channels"
            onChange={(event) => {
              const mode = CHANNEL_MODES.find((m) => m === event.target.value);
              if (mode) setChannels(mode);
            }}
          >
            {channels.mixed && <option value="">{t.inspector.audio.channelsMixed}</option>}
            {CHANNEL_MODES.map((mode) => (
              <option key={mode} value={mode}>
                {t.inspector.audio.channelModes[mode]}
              </option>
            ))}
          </NativeSelect>
        </FieldGroup>
      )}
      <SliderField
        label={t.inspector.audio.fadeIn}
        value={fadeIn.value}
        mixed={fadeIn.mixed}
        disabled={disabled || fadeInMax <= 0}
        min={0}
        max={Math.max(fadeInMax, frame)}
        step={frame}
        format={formatFade}
        parse={(text) => parseFade(text, fadeInMax)}
        unit={t.inspector.units.seconds}
        send={sendFadeIn}
      />
      {(fadeIn.value > 0 || fadeIn.mixed) && (
        <ChoiceSelect
          label={t.inspector.audio.fadeInCurve}
          value={fadeInCurve.mixed ? null : fadeInCurve.value}
          placeholder={t.inspector.mixed}
          options={FADE_CURVES}
          names={t.inspector.audio.fadeCurves}
          disabled={disabled}
          onChange={(value) =>
            void run(commands.setClipProperty(ids, { property: "fadeInCurve", value }, null, "commit"))
          }
          testId="inspector-fade-in-curve"
        />
      )}
      <SliderField
        label={t.inspector.audio.fadeOut}
        value={fadeOut.value}
        mixed={fadeOut.mixed}
        disabled={disabled || fadeOutMax <= 0}
        min={0}
        max={Math.max(fadeOutMax, frame)}
        step={frame}
        format={formatFade}
        parse={(text) => parseFade(text, fadeOutMax)}
        unit={t.inspector.units.seconds}
        send={sendFadeOut}
      />
      {(fadeOut.value > 0 || fadeOut.mixed) && (
        <ChoiceSelect
          label={t.inspector.audio.fadeOutCurve}
          value={fadeOutCurve.mixed ? null : fadeOutCurve.value}
          placeholder={t.inspector.mixed}
          options={FADE_CURVES}
          names={t.inspector.audio.fadeCurves}
          disabled={disabled}
          onChange={(value) =>
            void run(commands.setClipProperty(ids, { property: "fadeOutCurve", value }, null, "commit"))
          }
          testId="inspector-fade-out-curve"
        />
      )}
    </>
  );
}
