import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { mockCommands } from "@/bindings";
import { NO_STRIP, projectState, track } from "@/features/inspector/testProject";
import { t } from "@/i18n";
import { useProjectStore } from "@/stores/projectStore";
import { useUiStore } from "@/stores/uiStore";

import { COMPRESSOR_PRESETS, DEFAULT_DUCK, EQ_PRESETS } from "./audioFx";
import { MixerPanel } from "./MixerPanel";

let calls: [string, unknown][];
const flush = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));

const show = (music = track("music", "audio", [])) =>
  useProjectStore.setState({
    state: projectState([track("titles", "text", []), track("voice", "video", [], true), music]),
  });

beforeEach(() => {
  calls = [];
  // Radix measures the slider thumb; jsdom has no ResizeObserver.
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  show();
  mockCommands({
    setTrackAudio: (args) => (calls.push(["setTrackAudio", args]), null),
    setTrackVolume: (args) => (calls.push(["setTrackVolume", args]), null),
    setMasterVolume: (args) => (calls.push(["setMasterVolume", args]), null),
    setTrackFlag: (args) => (calls.push(["setTrackFlag", args]), null),
  });
});

afterEach(() => {
  useProjectStore.setState({ state: null });
});

const type = (testId: string, text: string) => {
  const field = screen.getByTestId(testId);
  fireEvent.change(field, { target: { value: text } });
  fireEvent.blur(field);
};

describe("MixerPanel", () => {
  it("has a row for every track with sound, locked ones too, and the master", () => {
    render(<MixerPanel />);
    expect(screen.queryByTestId("mixer-titles")).toBeNull();
    expect(screen.getByTestId("mixer-voice")).toBeTruthy();
    expect(screen.getByTestId("mixer-music")).toBeTruthy();
    expect(screen.getByTestId("mixer-master")).toBeTruthy();
  });

  it("sends volume, mute and pan of the right track, each as one commit", async () => {
    render(<MixerPanel />);
    type("mixer-voice-volume", "50");
    await flush();
    type("mixer-music-pan", "L40");
    await flush();
    type("mixer-master-volume", "80");
    await flush();
    fireEvent.click(screen.getByRole("button", { name: t.timeline.flags.muted.label("music") }));
    await flush();
    expect(calls).toEqual([
      ["setTrackVolume", { track: "voice", volume: 0.5, phase: "commit" }],
      ["setTrackAudio", { track: "music", audio: { ...NO_STRIP, pan: -0.4 }, phase: "commit" }],
      ["setMasterVolume", { volume: 0.8, phase: "commit" }],
      ["setTrackFlag", { track: "music", flag: "muted", value: true }],
    ]);
  });

  it("changes one part of a strip and keeps the others", async () => {
    const strip = { ...NO_STRIP, pan: 0.2, compressor: COMPRESSOR_PRESETS.music };
    show({ ...track("music", "audio", []), audio: strip });
    render(<MixerPanel />);
    expect(screen.getByTestId("mixer-music-compressor").dataset.active).toBe("true");
    expect(screen.getByTestId("mixer-music-eq").dataset.active).toBe("false");
    fireEvent.click(screen.getByTestId("mixer-music-eq"));
    fireEvent.change(screen.getByTestId("mixer-music-eq-field-preset"), { target: { value: "bass" } });
    await flush();
    const equalizer = EQ_PRESETS.bass;
    expect(calls).toEqual([
      ["setTrackAudio", { track: "music", audio: { ...strip, equalizer }, phase: "commit" }],
    ]);
  });

  it("lets music go quiet under speech and tunes how much", async () => {
    render(<MixerPanel />);
    fireEvent.click(screen.getByTestId("mixer-music-ducking"));
    fireEvent.change(screen.getByTestId("mixer-music-ducking-role"), { target: { value: "duck" } });
    await flush();
    const audio = { ...NO_STRIP, ducking: { duck: DEFAULT_DUCK } };
    expect(calls).toEqual([["setTrackAudio", { track: "music", audio, phase: "commit" }]]);

    act(() => show({ ...track("music", "audio", []), audio }));
    type("mixer-music-duck-amount", "20 dB");
    await flush();
    expect(calls.at(-1)).toEqual([
      "setTrackAudio",
      {
        track: "music",
        audio: { ...NO_STRIP, ducking: { duck: { ...DEFAULT_DUCK, amount: 20 } } },
        phase: "commit",
      },
    ]);
  });

  it("closes from its header", () => {
    useUiStore.setState({ mixerOpen: true });
    render(<MixerPanel />);
    fireEvent.click(screen.getByRole("button", { name: t.mixer.close }));
    expect(useUiStore.getState().mixerOpen).toBe(false);
  });
});
