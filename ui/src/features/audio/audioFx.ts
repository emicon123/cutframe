/**
 * Audio effects as the UI edits them (design `pro-audio.md` §6): the neutral values Rust leaves
 * out, presets, and what the number fields show and read. Pure; the sound itself is made in Rust.
 */
import type {
  AudioProps_Serialize,
  Compressor,
  Ducking,
  Equalizer,
  FadeCurve,
  TrackAudio,
  VoiceEffectKind,
} from "@/bindings";
import { clamp, parseNumber } from "@/features/inspector/values";
import { num } from "@/features/inspector/transformValues";

/** The generated type with every field present and every number finite. */
type Full<T> = { [K in keyof T]-?: NonNullable<T[K]> };

export type EqSettings = Full<Equalizer>;
export type CompressorSettings = Full<Compressor>;
export type DuckValues = Full<Extract<Ducking, { duck: unknown }>["duck"]>;

// ── Equaliser ─────────────────────────────────────────────────────────────────────────────────

export const EQ_BANDS = ["low", "lowMid", "mid", "highMid", "high"] as const;
export type EqBand = (typeof EQ_BANDS)[number];
/** Largest boost or cut of a band, dB. */
export const MAX_EQ_GAIN = 15;
/** The low cut: 0 = off, else this range in Hz. */
export const LOW_CUT_RANGE = [20, 400] as const;

export const FLAT_EQ: EqSettings = { lowCut: 0, low: 0, lowMid: 0, mid: 0, highMid: 0, high: 0 };

export function eqOf(value: Equalizer | null | undefined): EqSettings {
  return {
    lowCut: num(value?.lowCut, 0),
    low: num(value?.low, 0),
    lowMid: num(value?.lowMid, 0),
    mid: num(value?.mid, 0),
    highMid: num(value?.highMid, 0),
    high: num(value?.high, 0),
  };
}

const eq = (values: Partial<EqSettings>): EqSettings => ({ ...FLAT_EQ, ...values });

export const EQ_PRESETS = {
  flat: FLAT_EQ,
  voice: eq({ lowCut: 80, lowMid: -3, highMid: 3, high: 2 }),
  warm: eq({ low: 3, lowMid: 2, high: -2 }),
  bright: eq({ highMid: 2, high: 5 }),
  bass: eq({ low: 7, lowMid: 2 }),
  /** Makes room for a voice over music. */
  underVoice: eq({ mid: -4, highMid: -5 }),
} as const satisfies Record<string, EqSettings>;
export type EqPreset = keyof typeof EQ_PRESETS;
export const EQ_PRESET_IDS = Object.keys(EQ_PRESETS) as EqPreset[];

/** The entry of `presets` equal to `value`; `null` for settings of the user's own. */
export function presetOf<K extends string, T extends object>(
  presets: Readonly<Record<K, T>>,
  value: T,
): K | null {
  const wanted = Object.entries(value) as [keyof T, unknown][];
  return (
    (Object.keys(presets) as K[]).find((id) => wanted.every(([key, v]) => presets[id][key] === v)) ?? null
  );
}

/** A low cut slider position → Hz; everything below the range is off. */
export const lowCutFromSlider = (hz: number): number =>
  hz < LOW_CUT_RANGE[0] ? 0 : Math.min(hz, LOW_CUT_RANGE[1]);

// ── Compressor ────────────────────────────────────────────────────────────────────────────────

export const DEFAULT_COMPRESSOR: CompressorSettings = {
  threshold: -20,
  ratio: 3,
  attack: 10,
  release: 150,
  makeup: 4,
};

export function compressorOf(value: Compressor | null | undefined): CompressorSettings {
  const base = DEFAULT_COMPRESSOR;
  return {
    threshold: num(value?.threshold, base.threshold),
    ratio: num(value?.ratio, base.ratio),
    attack: num(value?.attack, base.attack),
    release: num(value?.release, base.release),
    makeup: num(value?.makeup, base.makeup),
  };
}

export const COMPRESSOR_PRESETS = {
  voice: DEFAULT_COMPRESSOR,
  strong: { threshold: -28, ratio: 6, attack: 5, release: 120, makeup: 9 },
  music: { threshold: -16, ratio: 2, attack: 30, release: 300, makeup: 2 },
  limiter: { threshold: -6, ratio: 20, attack: 0.5, release: 80, makeup: 0 },
} as const satisfies Record<string, CompressorSettings>;
export type CompressorPreset = keyof typeof COMPRESSOR_PRESETS;
export const COMPRESSOR_PRESET_IDS = Object.keys(COMPRESSOR_PRESETS) as CompressorPreset[];

/** The fields of a compressor with their ranges, in the order they are shown. */
export const COMPRESSOR_FIELDS = [
  { id: "threshold", min: -60, max: 0, step: 1, unit: "db" },
  { id: "ratio", min: 1, max: 20, step: 0.5, unit: "ratio" },
  { id: "attack", min: 0.1, max: 200, step: 0.1, unit: "ms" },
  { id: "release", min: 10, max: 2000, step: 10, unit: "ms" },
  { id: "makeup", min: 0, max: 24, step: 0.5, unit: "db" },
] as const satisfies readonly FieldRange<keyof CompressorSettings>[];

// ── Ducking and the track strip ───────────────────────────────────────────────────────────────

export type FieldRange<K extends string> = {
  id: K;
  min: number;
  max: number;
  step: number;
  unit: "db" | "ms" | "ratio";
};

export const DEFAULT_DUCK: DuckValues = { amount: 14, threshold: -40, attack: 120, release: 700 };

export const DUCK_FIELDS = [
  { id: "amount", min: 0, max: 40, step: 1, unit: "db" },
  { id: "threshold", min: -60, max: 0, step: 1, unit: "db" },
  { id: "attack", min: 5, max: 2000, step: 5, unit: "ms" },
  { id: "release", min: 50, max: 5000, step: 50, unit: "ms" },
] as const satisfies readonly FieldRange<keyof DuckValues>[];

export const DUCKING_ROLES = ["trigger", "duck", "ignore"] as const;
export type DuckingRole = (typeof DUCKING_ROLES)[number];

/** A track's part in ducking and, when it is ducked, how. */
export function duckingOf(ducking: Ducking | null | undefined): { role: DuckingRole; duck: DuckValues } {
  if (ducking == null || typeof ducking === "string")
    return { role: ducking ?? "trigger", duck: DEFAULT_DUCK };
  const { duck } = ducking;
  return {
    role: "duck",
    duck: {
      amount: num(duck.amount, DEFAULT_DUCK.amount),
      threshold: num(duck.threshold, DEFAULT_DUCK.threshold),
      attack: num(duck.attack, DEFAULT_DUCK.attack),
      release: num(duck.release, DEFAULT_DUCK.release),
    },
  };
}

/** The strip with every field present, ready to be sent back with one of them changed. */
export type StripSettings = {
  pan: number;
  equalizer: EqSettings;
  compressor: CompressorSettings | null;
  ducking: Ducking;
};

export function stripOf(audio: TrackAudio | null | undefined): StripSettings {
  const { role, duck } = duckingOf(audio?.ducking);
  return {
    pan: num(audio?.pan, 0),
    equalizer: eqOf(audio?.equalizer),
    compressor: audio?.compressor ? compressorOf(audio.compressor) : null,
    ducking: role === "duck" ? { duck } : role,
  };
}

// ── Clip effects ──────────────────────────────────────────────────────────────────────────────

export const VOICE_EFFECTS: readonly VoiceEffectKind[] = [
  "chipmunk",
  "monster",
  "robot",
  "telephone",
  "echo",
  "reverb",
];
/** The strength a voice effect starts with. */
export const DEFAULT_VOICE_AMOUNT = 0.5;
/** Largest pitch change either way, semitones. */
export const MAX_PITCH = 12;

export type ClipFx = {
  denoise: number;
  /** The background noise was measured; without it noise reduction does nothing. */
  noiseLearned: boolean;
  pitch: number;
  enhance: number;
  equalizer: EqSettings;
  compressor: CompressorSettings | null;
  voice: { kind: VoiceEffectKind; amount: number } | null;
};

/** The effects of a clip; Rust leaves them out while nothing is set. */
export function fxOf(audio: Pick<AudioProps_Serialize, "fx"> | null | undefined): ClipFx {
  const fx = audio?.fx;
  return {
    denoise: num(fx?.denoise, 0),
    noiseLearned: (fx?.noiseProfile.length ?? 0) > 0,
    pitch: num(fx?.pitch, 0),
    enhance: num(fx?.enhance, 0),
    equalizer: eqOf(fx?.equalizer),
    compressor: fx?.compressor ? compressorOf(fx.compressor) : null,
    voice: fx?.voice ? { kind: fx.voice.kind, amount: num(fx.voice.amount, DEFAULT_VOICE_AMOUNT) } : null,
  };
}

// ── Fades ─────────────────────────────────────────────────────────────────────────────────────

export const FADE_CURVES: readonly FadeCurve[] = ["linear", "equalPower", "smooth", "slow", "fast"];

/** The gain at `x` (0..=1) of a fade, as `FadeCurve::gain` in Rust: only for drawing the ramp. */
export function fadeGain(curve: FadeCurve, x: number): number {
  switch (curve) {
    case "linear":
      return x;
    case "equalPower":
      return Math.sin((x * Math.PI) / 2);
    case "smooth":
      return x * x * (3 - 2 * x);
    case "slow":
      return x ** 3;
    case "fast":
      return 1 - (1 - x) ** 3;
  }
}

// ── Numbers ───────────────────────────────────────────────────────────────────────────────────

/** At most one decimal, with a real minus sign: "−3.5", "12". */
export function formatSetting(value: number): string {
  const rounded = Math.round(value * 10) / 10;
  return rounded < 0 ? `−${-rounded}` : String(rounded + 0);
}

/** A typed setting within `min..=max`; a unit after the number and both minus signs are accepted. */
export function parseSetting(text: string, min: number, max: number): number | null {
  const cleaned = text
    .replace("−", "-")
    .replace(/\s*(db|ms|hz|:1|st)\s*$/i, "")
    .trim();
  const value = parseNumber(cleaned);
  return value === null ? null : clamp(value, min, max);
}

// ── Loudness targets ──────────────────────────────────────────────────────────────────────────

/** Integrated loudness targets, LUFS: YouTube and most streaming, podcasts, European television. */
export const LOUDNESS_TARGETS = [-14, -16, -23] as const;
export type LoudnessTarget = (typeof LOUDNESS_TARGETS)[number];
