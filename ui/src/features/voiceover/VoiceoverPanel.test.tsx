import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { mockCommands } from "@/bindings";
import type { Preferences } from "@/features/preferences/preferences";
import { usePreferencesStore } from "@/features/preferences/preferencesStore";
import { t } from "@/i18n";

import { VoiceoverPanel } from "./VoiceoverPanel";
import { useVoiceoverStore } from "./voiceoverStore";

const PREFS: Preferences = {
  schemaVersion: 6,
  autosaveInterval: null,
  defaultImageDuration: 0,
  defaultTransitionDuration: 0,
  language: "en",
  cacheDir: "",
  favoriteEffects: [],
  recordingInput: null,
  recordingChannel: "mix",
  recordingCountdown: true,
  recordingTimelineSound: true,
  recordingLatency: 0,
  recordingPlayTimeline: true,
  useProxies: true,
  autoProxies: true,
  autoRenderCache: true,
  videoCacheLimitGb: 20,
};

beforeEach(() => {
  usePreferencesStore.setState({ preferences: PREFS });
  useVoiceoverStore.setState({
    phase: { kind: "monitoring" },
    devices: [{ id: "mic", name: "USB mic", isDefault: true, channels: 1 }],
    info: { input: "mic", name: "USB mic", sampleRate: 48000, channels: 1 },
  });
  mockCommands({ setPreferences: ({ preferences }) => ({ ...PREFS, ...preferences }) });
});

afterEach(() => {
  useVoiceoverStore.setState({ phase: { kind: "closed" }, devices: [], info: null, aligning: false });
  usePreferencesStore.setState({ preferences: null });
});

describe("VoiceoverPanel", () => {
  it("disables Play timeline sound while Play the timeline is off", () => {
    render(<VoiceoverPanel />);
    const play = screen.getByLabelText(t.voiceover.playTimeline);
    const sound = screen.getByLabelText(t.voiceover.timelineSound);
    expect((play as HTMLInputElement).checked).toBe(true);
    expect((sound as HTMLInputElement).disabled).toBe(false);
    fireEvent.click(play);
    expect((play as HTMLInputElement).checked).toBe(false);
    expect((sound as HTMLInputElement).disabled).toBe(true);
  });

  it("shows the alignment progress of a stopped take", () => {
    render(<VoiceoverPanel />);
    act(() => useVoiceoverStore.setState({ phase: { kind: "finishing" }, aligning: false }));
    expect(screen.getByText(t.voiceover.adding)).toBeTruthy();
    act(() => useVoiceoverStore.setState({ aligning: 0.425 }));
    expect(screen.getByText(t.voiceover.aligning(42))).toBeTruthy();
    act(() => useVoiceoverStore.setState({ aligning: null }));
    expect(screen.getByText(t.voiceover.aligning(null))).toBeTruthy();
  });
});
