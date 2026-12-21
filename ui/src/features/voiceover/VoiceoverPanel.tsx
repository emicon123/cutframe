/**
 * The Voiceover panel (F2.78, design `audio-basics.md` §6.4). It takes the inspector column while
 * open: microphone and input pickers, the input meter, the countdown, play-timeline and
 * timeline-sound toggles, Record / Stop / Discard with the take's length, the alignment progress
 * of a stopped take, and the problem or no-signal hints. The meter
 * and the length are written straight to the DOM, so a take never re-renders the panel per event.
 * Keys: R records while focus is in the panel; Space or Escape stops a take, Escape cancels the
 * countdown. Everything else in the editor is disabled while a take runs.
 */
import { Circle, Mic, Square, Trash2, X } from "lucide-react";
import { type KeyboardEvent as ReactKeyboardEvent, useEffect, useId } from "react";

import type { InputChannel } from "@/bindings";
import { Button } from "@/components/ui/button";
import { NativeSelect } from "@/components/ui/native-select";
import { HorizontalMeter } from "@/features/audio/LevelMeters";
import { RECORDER_INPUT } from "@/features/audio/meters";
import { isTextEntry } from "@/features/editor/shortcuts";
import { usePreferencesStore } from "@/features/preferences/preferencesStore";
import { t } from "@/i18n";
import { isMac } from "@/lib/platform";
import { formatTenths } from "@/lib/time";

import { isRecording, type RecorderFailure, type RecorderPhase } from "./recorderMachine";
import {
  closeVoiceover,
  countdownOn,
  discard,
  playTimelineOn,
  record,
  selectChannel,
  selectInput,
  setCountdown,
  setPlayTimeline,
  setTimelineSound,
  startRecorder,
  stop,
  timelineSoundOn,
  useVoiceoverStore,
} from "./voiceoverStore";

const CHANNELS: readonly InputChannel[] = ["mix", "first", "second"];

/** Keeps an element's text at the take's length without re-rendering. */
function bindElapsed(element: HTMLElement | null) {
  if (!element) return;
  const show = (recorded: number) => {
    element.textContent = formatTenths(recorded);
  };
  show(useVoiceoverStore.getState().recorded);
  return useVoiceoverStore.subscribe((s, previous) => {
    if (s.recorded !== previous.recorded) show(s.recorded);
  });
}

/** Space and Escape stop a take (Escape cancels the countdown) wherever focus is. */
function useStopKeys(active: boolean) {
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== " " && event.key !== "Escape") return;
      if (event.repeat) {
        event.preventDefault();
        return;
      }
      event.preventDefault();
      event.stopPropagation();
      void stop();
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [active]);
}

function failureText(failure: RecorderFailure): string {
  const v = t.voiceover;
  switch (failure) {
    case "noDevices":
      return v.noDevices;
    case "blocked":
      return t.errors.kinds.microphoneBlocked;
    case "lost":
      return v.problems.deviceLost;
    case "openFailed":
      return v.openFailed;
  }
}

export function VoiceoverPanel() {
  const phase = useVoiceoverStore((s) => s.phase);
  const recording = isRecording(phase);
  useStopKeys(recording);

  const onKeyDown = (event: ReactKeyboardEvent) => {
    if (event.key.toLowerCase() !== "r" || event.ctrlKey || event.metaKey || event.altKey) return;
    if (isTextEntry(event.target) || event.target instanceof HTMLSelectElement) return;
    if (phase.kind !== "monitoring") return;
    event.preventDefault();
    event.stopPropagation();
    record();
  };

  return (
    <section
      className="flex h-full flex-col bg-panel"
      aria-label={t.voiceover.title}
      data-testid="voiceover-panel"
      data-phase={phase.kind}
      onKeyDown={onKeyDown}
    >
      <header className="flex h-9 shrink-0 items-center gap-2 border-b pr-1 pl-3">
        <Mic className="size-4 text-muted-foreground" aria-hidden />
        <h2 className="flex-1 font-semibold">{t.voiceover.title}</h2>
        <Button
          variant="ghost"
          size="icon-xs"
          aria-label={t.voiceover.close}
          title={t.voiceover.close}
          disabled={recording}
          data-testid="voiceover-close"
          onClick={closeVoiceover}
        >
          <X />
        </Button>
      </header>
      <div className="grid min-h-0 flex-1 content-start gap-3 overflow-y-auto p-3">
        <p className="text-xs text-muted-foreground">{t.voiceover.hint}</p>
        <Body phase={phase} />
      </div>
    </section>
  );
}

function Body({ phase }: { phase: RecorderPhase }) {
  switch (phase.kind) {
    case "closed":
    case "opening":
      return (
        <p className="text-sm text-muted-foreground" data-testid="voiceover-opening">
          {t.voiceover.opening}
        </p>
      );
    case "failed":
      return (
        <div className="grid gap-2">
          <p role="alert" className="text-sm text-destructive" data-testid="voiceover-failure">
            {failureText(phase.failure)}
          </p>
          <div>
            <Button
              variant="outline"
              size="sm"
              data-testid="voiceover-retry"
              onClick={() => void startRecorder()}
            >
              {t.voiceover.retry}
            </Button>
          </div>
        </div>
      );
    default:
      return <Recorder phase={phase} />;
  }
}

function Recorder({ phase }: { phase: RecorderPhase }) {
  const devices = useVoiceoverStore((s) => s.devices);
  const input = useVoiceoverStore((s) => s.info?.input ?? null);
  const channel = useVoiceoverStore((s) => s.channel);
  const problem = useVoiceoverStore((s) => s.problem);
  const noSignal = useVoiceoverStore((s) => s.noSignal);
  const countdown = usePreferencesStore((s) => countdownOn(s.preferences));
  const timelineSound = usePreferencesStore((s) => timelineSoundOn(s.preferences));
  const playTimeline = usePreferencesStore((s) => playTimelineOn(s.preferences));
  const ids = { device: useId(), channel: useId(), countdown: useId(), play: useId(), sound: useId() };
  const v = t.voiceover;

  const busy = phase.kind !== "monitoring";
  const device = devices.find((d) => d.id === input) ?? devices.find((d) => d.isDefault);
  const take = phase.kind === "recording" || phase.kind === "starting";

  return (
    <div className="grid gap-3">
      <div className="grid gap-1.5">
        <label htmlFor={ids.device} className="text-xs text-muted-foreground">
          {v.device}
        </label>
        <NativeSelect
          id={ids.device}
          className="h-8"
          value={device?.id ?? ""}
          disabled={busy}
          data-testid="voiceover-device"
          onChange={(e) => selectInput(e.target.value || null)}
        >
          {devices.map((d) => (
            <option key={d.id} value={d.id}>
              {d.isDefault ? v.defaultDevice(d.name) : d.name}
            </option>
          ))}
        </NativeSelect>
      </div>
      {(device?.channels ?? 1) >= 2 && (
        <div className="grid gap-1.5">
          <label htmlFor={ids.channel} className="text-xs text-muted-foreground">
            {v.channel}
          </label>
          <NativeSelect
            id={ids.channel}
            className="h-8"
            value={channel}
            disabled={busy}
            data-testid="voiceover-channel"
            onChange={(e) => selectChannel(e.target.value as InputChannel)}
          >
            {CHANNELS.map((c) => (
              <option key={c} value={c}>
                {v.channels[c]}
              </option>
            ))}
          </NativeSelect>
        </div>
      )}

      <div className="grid gap-1.5">
        <span className="text-xs text-muted-foreground">{v.level}</span>
        <HorizontalMeter meterKey={RECORDER_INPUT} label={v.level} />
        {noSignal && (
          <p className="text-xs text-warning" data-testid="voiceover-no-signal">
            {isMac() ? v.noSignal.mac : v.noSignal.windows}
          </p>
        )}
      </div>

      <label htmlFor={ids.countdown} className="flex items-center gap-2 text-sm">
        <input
          id={ids.countdown}
          type="checkbox"
          className="size-4 accent-primary"
          checked={countdown}
          disabled={busy}
          data-testid="voiceover-countdown"
          onChange={(e) => setCountdown(e.target.checked)}
        />
        {v.countdown}
      </label>
      <div className="grid gap-0.5">
        <label htmlFor={ids.play} className="flex items-center gap-2 text-sm">
          <input
            id={ids.play}
            type="checkbox"
            className="size-4 accent-primary"
            checked={playTimeline}
            disabled={busy}
            data-testid="voiceover-play-timeline"
            onChange={(e) => setPlayTimeline(e.target.checked)}
          />
          {v.playTimeline}
        </label>
        <p className="pl-6 text-xs text-muted-foreground">{v.playTimelineHint}</p>
      </div>
      <div className="grid gap-0.5 has-disabled:opacity-50">
        <label htmlFor={ids.sound} className="flex items-center gap-2 text-sm">
          <input
            id={ids.sound}
            type="checkbox"
            className="size-4 accent-primary"
            checked={timelineSound}
            disabled={busy || !playTimeline}
            data-testid="voiceover-timeline-sound"
            onChange={(e) => setTimelineSound(e.target.checked)}
          />
          {v.timelineSound}
        </label>
        <p className="pl-6 text-xs text-muted-foreground">{v.timelineSoundHint}</p>
      </div>

      <Controls phase={phase} take={take} />

      {problem && (
        <p role="alert" className="text-xs text-warning" data-testid="voiceover-problem">
          {v.problems[problem]}
        </p>
      )}
    </div>
  );
}

/** A stopped take being added: "Aligning the voiceover… 42%" during drift correction. */
function Finishing() {
  const aligning = useVoiceoverStore((s) => s.aligning);
  const percent = typeof aligning === "number" ? Math.floor(aligning * 100) : null;
  return (
    <p
      className="text-center text-sm text-muted-foreground"
      aria-live="polite"
      data-testid="voiceover-adding"
      data-aligning={aligning === false ? "false" : "true"}
    >
      {aligning === false ? t.voiceover.adding : t.voiceover.aligning(percent)}
    </p>
  );
}

function Controls({ phase, take }: { phase: RecorderPhase; take: boolean }) {
  const v = t.voiceover;
  if (phase.kind === "countdown") {
    return (
      <div className="grid gap-2">
        <p
          className="text-center text-2xl font-semibold tabular-nums"
          aria-live="assertive"
          data-testid="voiceover-countdown-label"
        >
          {v.countdownLabel(phase.remaining)}
        </p>
        <Button variant="outline" data-testid="voiceover-cancel" onClick={() => void stop()}>
          {v.cancelCountdown}
        </Button>
      </div>
    );
  }
  if (take) {
    return (
      <div className="grid gap-2">
        <p className="flex items-center justify-center gap-2 text-lg tabular-nums" aria-live="polite">
          <Circle className="size-3 fill-destructive text-destructive" aria-hidden />
          <span className="sr-only">{v.recording}</span>
          <span ref={bindElapsed} data-testid="voiceover-elapsed" />
        </p>
        <div className="grid grid-cols-2 gap-2">
          <Button title={v.stopTip} data-testid="voiceover-stop" onClick={() => void stop()}>
            <Square />
            {v.stop}
          </Button>
          <Button
            variant="outline"
            title={v.discardTip}
            data-testid="voiceover-discard"
            onClick={() => void discard()}
          >
            <Trash2 />
            {v.discard}
          </Button>
        </div>
      </div>
    );
  }
  if (phase.kind === "finishing") return <Finishing />;
  return (
    <Button variant="destructive" title={v.recordTip} data-testid="voiceover-record" onClick={record}>
      <Circle className="fill-current" />
      {v.record}
    </Button>
  );
}
