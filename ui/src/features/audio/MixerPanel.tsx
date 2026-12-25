/**
 * The mixer (F3.24, F3.16, design `pro-audio.md` §6.2): one row per track with sound (mute, level,
 * volume, pan, equaliser, compressor and its part in ducking) and the master. Opened under the
 * timeline toolbar. Mix controls work on locked tracks too.
 */
import { SlidersVertical, Volume2, VolumeX, X } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";

import { commands, type EditPhase } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Slider } from "@/components/ui/slider";
import { NumberField } from "@/features/inspector/fields";
import { createSliderGesture } from "@/features/inspector/sliderGesture";
import {
  formatPan,
  formatVolume,
  MAX_VOLUME_PERCENT,
  panFromSlider,
  panToSlider,
  parsePan,
  parseVolume,
  volumeFromSlider,
  volumeToSlider,
} from "@/features/inspector/values";
import { usePreviewOccluder } from "@/features/preview/occlusion";
import { setTrackFlag } from "@/features/timeline/editActions";
import { createHeaderSelector, type HeaderTrack } from "@/features/timeline/headerTracks";
import { t } from "@/i18n";
import { beginGesture, type GestureSender } from "@/ipc/gesture";
import { displayTrackName } from "@/lib/defaultNames";
import { cn } from "@/lib/utils";
import { useProjectStore } from "@/stores/projectStore";
import { useUiStore } from "@/stores/uiStore";

import {
  compressorOf,
  DUCK_FIELDS,
  DUCKING_ROLES,
  duckingOf,
  FLAT_EQ,
  presetOf,
  type StripSettings,
  stripOf,
} from "./audioFx";
import { ChoiceSelect, CompressorFields, EqualizerFields, SettingSliders } from "./fxFields";
import { HorizontalMeter } from "./LevelMeters";
import { LoudnessButton } from "./LoudnessButton";
import { LimiterSwitch } from "./MasterStrip";
import { MASTER_LEFT, MASTER_RIGHT, trackMeterKey } from "./meters";

const tm = t.mixer;

/** The columns: name with mute and meter, volume, pan, then the effects. */
const ROW =
  "grid grid-cols-[minmax(8rem,12rem)_minmax(9rem,16rem)_minmax(8rem,12rem)_1fr] items-center gap-3";

export function MixerPanel() {
  const [selectHeaders] = useState(createHeaderSelector);
  const tracks = useProjectStore((s) => (s.state ? selectHeaders(s.state.project.tracks) : null));
  const close = useUiStore((s) => s.setMixerOpen);
  if (!tracks) return null;
  const audible = tracks.filter((track) => track.kind === "video" || track.kind === "audio");
  return (
    <section
      className="flex max-h-60 shrink-0 flex-col border-b bg-panel"
      aria-label={tm.title}
      data-testid="mixer"
    >
      <div className="flex h-8 shrink-0 items-center gap-2 border-b px-2">
        <SlidersVertical className="size-3.5 text-muted-foreground" aria-hidden />
        <h3 className="text-xs font-semibold">{tm.title}</h3>
        <Button
          variant="ghost"
          size="icon-xs"
          className="ml-auto"
          aria-label={tm.close}
          title={tm.close}
          onClick={() => close(false)}
        >
          <X className="size-3.5" aria-hidden />
        </Button>
      </div>
      <div className="min-h-0 flex-1 overflow-auto px-3 py-1">
        {audible.map((track) => (
          <TrackStrip key={track.id} track={track} />
        ))}
        <MasterRow />
      </div>
    </section>
  );
}

function TrackStrip({ track }: { track: HeaderTrack }) {
  const name = displayTrackName(track.name);
  const strip = stripOf(track.audio);
  const send =
    <K extends keyof StripSettings>(field: K): GestureSender<StripSettings[K]> =>
    (value, phase) =>
      commands.setTrackAudio(track.id, { ...strip, [field]: value }, phase);
  const { role, duck } = duckingOf(strip.ducking);
  const sendDucking = send("ducking");
  const testId = `mixer-${track.id}`;
  const MuteIcon = track.muted ? VolumeX : Volume2;
  const muteText = t.timeline.flags.muted;
  return (
    <div role="group" aria-label={name} className={cn(ROW, "border-b py-1.5")} data-testid={testId}>
      <div className="grid min-w-0 gap-1">
        <div className="flex min-w-0 items-center gap-1">
          <Button
            variant="ghost"
            size="icon-xs"
            aria-label={muteText.label(name)}
            aria-pressed={track.muted}
            title={track.muted ? muteText.on : muteText.off}
            className={cn(track.muted && "bg-accent text-primary")}
            onClick={() => void setTrackFlag(track.id, "muted", !track.muted)}
          >
            <MuteIcon className="size-3.5" aria-hidden />
          </Button>
          <span className="truncate text-xs font-medium" title={name}>
            {name}
          </span>
        </div>
        <HorizontalMeter meterKey={trackMeterKey(track.id)} label={tm.level(name)} className="h-1" />
      </div>
      <VolumeControl
        label={t.timeline.trackVolume.label(name)}
        value={track.volume ?? 1}
        send={(volume, phase) => commands.setTrackVolume(track.id, volume, phase)}
        testId={`${testId}-volume`}
      />
      <MixSlider
        label={tm.pan(name)}
        value={strip.pan}
        min={-100}
        max={100}
        toSlider={panToSlider}
        fromSlider={panFromSlider}
        format={formatPan}
        parse={parsePan}
        resetValue={0}
        send={send("pan")}
        testId={`${testId}-pan`}
      />
      <div className="flex items-center gap-1">
        <StripPopover
          label={tm.equalizer}
          name={name}
          active={presetOf({ flat: FLAT_EQ }, strip.equalizer) === null}
          testId={`${testId}-eq`}
        >
          <EqualizerFields value={strip.equalizer} send={send("equalizer")} testId={`${testId}-eq-field`} />
        </StripPopover>
        <StripPopover
          label={tm.compressor}
          name={name}
          active={strip.compressor !== null}
          testId={`${testId}-compressor`}
        >
          <CompressorFields
            enabled={{ value: strip.compressor !== null, mixed: false }}
            value={compressorOf(strip.compressor)}
            send={send("compressor")}
            testId={`${testId}-compressor-field`}
          />
        </StripPopover>
        <StripPopover label={tm.ducking} name={name} active={role === "duck"} testId={`${testId}-ducking`}>
          <ChoiceSelect
            label={tm.duckingRole}
            value={role}
            options={DUCKING_ROLES}
            names={tm.duckingRoles}
            onChange={(next) => void beginGesture(sendDucking).commit(next === "duck" ? { duck } : next)}
            testId={`${testId}-ducking-role`}
          />
          <p className="text-xs text-muted-foreground">{tm.duckingHints[role]}</p>
          {role === "duck" && (
            <SettingSliders
              fields={DUCK_FIELDS}
              labels={tm.duckFields}
              value={duck}
              send={(value, phase) => sendDucking({ duck: value }, phase)}
              testId={`${testId}-duck`}
            />
          )}
        </StripPopover>
      </div>
    </div>
  );
}

function MasterRow() {
  const volume = useProjectStore((s) => s.state?.project.masterVolume ?? 1);
  return (
    <div role="group" aria-label={t.timeline.master} className={cn(ROW, "py-1.5")} data-testid="mixer-master">
      <div className="grid gap-1">
        <span className="text-xs font-semibold">{t.timeline.master}</span>
        <div className="grid gap-0.5">
          <HorizontalMeter meterKey={MASTER_LEFT} label={tm.masterLeft} className="h-1" />
          <HorizontalMeter meterKey={MASTER_RIGHT} label={tm.masterRight} className="h-1" />
        </div>
      </div>
      <VolumeControl
        label={t.timeline.masterVolume}
        value={volume}
        send={(value, phase) => commands.setMasterVolume(value, phase)}
        testId="mixer-master-volume"
      />
      <LimiterSwitch />
      <div>
        <LoudnessButton />
      </div>
    </div>
  );
}

/** A button that opens a strip's settings; marked while they do something. */
function StripPopover({
  label,
  name,
  active,
  testId,
  children,
}: {
  label: string;
  /** The track's name. */
  name: string;
  active: boolean;
  testId: string;
  children: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  usePreviewOccluder(open);
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          variant={active ? "secondary" : "ghost"}
          size="xs"
          aria-label={tm.settingsOf(label, name)}
          data-active={active}
          data-testid={testId}
          className={cn(active && "text-primary")}
        >
          {label}
        </Button>
      </PopoverTrigger>
      <PopoverContent
        side="top"
        align="end"
        className="flex max-h-(--radix-popover-content-available-height) w-72 flex-col gap-3 overflow-y-auto p-3"
        data-testid={`${testId}-popover`}
      >
        <h4 className="text-xs font-semibold">{tm.settingsOf(label, name)}</h4>
        {children}
      </PopoverContent>
    </Popover>
  );
}

function VolumeControl(props: {
  label: string;
  value: number;
  send: (value: number, phase: EditPhase) => Promise<unknown>;
  testId: string;
}) {
  return (
    <MixSlider
      {...props}
      min={0}
      max={MAX_VOLUME_PERCENT}
      toSlider={volumeToSlider}
      fromSlider={volumeFromSlider}
      format={formatVolume}
      parse={parseVolume}
      unit={t.inspector.units.percent}
      resetValue={1}
    />
  );
}

/** A slider with its number in one row, without a visible label. */
function MixSlider({
  label,
  value,
  min,
  max,
  toSlider,
  fromSlider,
  format,
  parse,
  unit,
  resetValue,
  send,
  testId,
}: {
  label: string;
  value: number;
  min: number;
  max: number;
  toSlider: (value: number) => number;
  fromSlider: (position: number) => number;
  format: (value: number) => string;
  parse: (text: string) => number | null;
  unit?: string;
  /** A double-click on the slider sets this. */
  resetValue: number;
  send: GestureSender<number>;
  testId: string;
}) {
  const [gesture] = useState(createSliderGesture);
  // A drag still open when the mixer closes is cancelled.
  useEffect(() => () => gesture.cancel(), [gesture]);
  return (
    <div className="flex items-center gap-2">
      <Slider
        aria-label={label}
        data-testid={`${testId}-slider`}
        min={min}
        max={max}
        value={[toSlider(value)]}
        onPointerDown={gesture.pointerDown}
        onKeyDown={gesture.keyDown}
        onPointerUp={gesture.pointerUp}
        onLostPointerCapture={gesture.cancel}
        onDoubleClick={() => {
          if (value !== resetValue) void beginGesture(send).commit(resetValue);
        }}
        onValueChange={([next]) => {
          if (next !== undefined) gesture.change(fromSlider(next), send);
        }}
        onValueCommit={([next]) => {
          if (next !== undefined) gesture.commit(fromSlider(next), send);
        }}
      />
      <NumberField
        aria-label={label}
        className="w-16"
        value={value}
        format={format}
        parse={parse}
        unit={unit}
        testId={testId}
        onCommit={(next) => void beginGesture(send).commit(next)}
      />
    </div>
  );
}
