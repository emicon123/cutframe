import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { type AudioProps_Serialize, mockCommands } from "@/bindings";
import { COMPRESSOR_PRESETS, DEFAULT_COMPRESSOR, EQ_PRESETS, FLAT_EQ } from "@/features/audio/audioFx";
import { useSoundJobStore } from "@/features/audio/soundJobs";
import { t } from "@/i18n";

import { AudioEffectsSection } from "./AudioEffectsSection";
import { AudioSection } from "./AudioSection";
import type { InspectorItem } from "./sections";
import { audio, clip, projectState, S, track } from "./testProject";

type Fx = NonNullable<AudioProps_Serialize["fx"]>;
const NO_FX: Fx = {
  denoise: 0,
  noiseProfile: [],
  pitch: 0,
  enhance: 0,
  equalizer: FLAT_EQ,
  compressor: null,
  voice: null,
};

const item = (id: string, overrides: Partial<AudioProps_Serialize> = {}, locked = false): InspectorItem => {
  const each = clip(id, { audio: audio(overrides) });
  return { clip: each, track: track("t", "video", [each], locked), media: null };
};

let calls: [string, unknown][];
const flush = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));
const sent = (property: string, value: unknown, clips = ["a"]) => [
  "setClipProperty",
  { clips, value: { property, value }, at: null, phase: "commit" },
];

const show = (...targets: InspectorItem[]) => {
  const { project } = projectState([]);
  return render(<AudioEffectsSection targets={targets} project={project} />);
};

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
  useSoundJobStore.setState({ job: null, target: -14 });
  mockCommands({
    setClipProperty: (args) => (calls.push(["setClipProperty", args]), null),
    normalizeClips: (args) => (calls.push(["normalizeClips", args]), "job-1"),
    reduceNoise: (args) => (calls.push(["reduceNoise", args]), "job-1"),
  });
});

const type = (testId: string, text: string) => {
  const field = screen.getByTestId(testId);
  fireEvent.change(field, { target: { value: text } });
  fireEvent.blur(field);
};
const choose = (testId: string, value: string) =>
  fireEvent.change(screen.getByTestId(testId), { target: { value } });

describe("AudioEffectsSection", () => {
  it("sends each effect as one commit", async () => {
    show(item("a"));
    type("fx-enhance", "60");
    await flush();
    type("fx-pitch", "−3");
    await flush();
    choose("fx-voice", "robot");
    await flush();
    type("fx-eq-low", "4,5 dB");
    await flush();
    choose("fx-eq-preset", "voice");
    await flush();
    fireEvent.click(screen.getByTestId("fx-compressor-on"));
    await flush();
    expect(calls).toEqual([
      sent("enhance", 0.6),
      sent("pitch", -3),
      sent("voiceEffect", { kind: "robot", amount: 0.5 }),
      sent("equalizer", { ...FLAT_EQ, low: 4.5 }),
      sent("equalizer", EQ_PRESETS.voice),
      sent("compressor", DEFAULT_COMPRESSOR),
    ]);
  });

  it("turns effects off again and edits the settings that are on", async () => {
    show(
      item("a", {
        fx: { ...NO_FX, voice: { kind: "echo", amount: 0.8 }, compressor: COMPRESSOR_PRESETS.strong },
      }),
    );
    type("fx-voice-amount", "30");
    await flush();
    choose("fx-voice", "none");
    await flush();
    type("fx-compressor-ratio", "4:1");
    await flush();
    fireEvent.click(screen.getByTestId("fx-compressor-on"));
    await flush();
    expect(calls).toEqual([
      sent("voiceEffect", { kind: "echo", amount: 0.3 }),
      sent("voiceEffect", null),
      sent("compressor", { ...COMPRESSOR_PRESETS.strong, ratio: 4 }),
      sent("compressor", null),
    ]);
  });

  it("offers the noise reduction strength once the noise is learned", async () => {
    const { unmount } = show(item("a"));
    expect(screen.queryByTestId("fx-denoise")).toBeNull();
    fireEvent.click(screen.getByTestId("reduce-noise"));
    await flush();
    expect(calls).toEqual([["reduceNoise", { clips: ["a"] }]]);
    expect(screen.getByTestId("reduce-noise-running")).toBeTruthy();
    // One job at a time.
    expect(screen.getByTestId<HTMLButtonElement>("normalize-clips").disabled).toBe(true);
    unmount();

    show(item("a", { fx: { ...NO_FX, denoise: 0.5, noiseProfile: [-60] } }));
    type("fx-denoise", "80");
    await flush();
    expect(calls.at(-1)).toEqual(sent("denoise", 0.8));
  });

  it("normalises the clips to the chosen target", async () => {
    show(item("a"), item("b"));
    choose("clip-loudness-target", "-16");
    fireEvent.click(screen.getByTestId("normalize-clips"));
    await flush();
    expect(calls).toEqual([["normalizeClips", { clips: ["a", "b"], target: -16 }]]);
  });

  it("shows different settings as mixed and equal ones as they are", () => {
    show(
      item("a", { fx: { ...NO_FX, enhance: 0.5, equalizer: EQ_PRESETS.bass } }),
      item("b", { fx: { ...NO_FX, enhance: 0.5 } }),
    );
    expect(screen.getByTestId<HTMLInputElement>("fx-enhance").value).toBe("50");
    expect(screen.getByTestId<HTMLInputElement>("fx-eq-low").placeholder).toBe(t.inspector.mixed);
  });

  it("is disabled on a locked track", () => {
    show(item("a", {}, true));
    for (const id of ["fx-voice", "fx-enhance", "normalize-clips", "reduce-noise", "fx-compressor-on"])
      expect(screen.getByTestId<HTMLInputElement>(id).disabled).toBe(true);
  });
});

describe("fade shapes", () => {
  it("shows for clips that fade and sends the shape", async () => {
    const { project } = projectState([]);
    render(<AudioSection targets={[item("a", { fadeIn: S / 2 })]} project={project} />);
    expect(screen.queryByTestId("inspector-fade-out-curve")).toBeNull();
    choose("inspector-fade-in-curve", "equalPower");
    await flush();
    expect(calls).toEqual([sent("fadeInCurve", "equalPower")]);
  });
});
