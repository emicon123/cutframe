import type {
  AudioExportFormat,
  EncoderKind,
  ExportCapabilities,
  ExportResolution,
  ExportSettings_Deserialize,
  ExportTarget_Deserialize,
  FrameRate,
  ProjectSettings,
  StillFormat,
  Time,
  VideoCodec,
} from "@/bindings";
import { t } from "@/i18n";
import { safeFileStem } from "@/lib/fileName";

import { defaultPreset, type ExportPresetId, PRESETS, sameFrameRate, type VideoChoice } from "./presets";

/** What the export produces: a video, the audio only or the current frame (task 0400). */
export type ExportKind = ExportTarget_Deserialize["kind"];

export const EXPORT_KINDS: readonly ExportKind[] = ["video", "audio", "still"];

export const AUDIO_FORMATS: readonly AudioExportFormat[] = ["wav", "mp3", "aac"];

export const STILL_FORMATS: readonly StillFormat[] = ["png", "jpeg"];

/** The file extension of each target, as Rust appends it (`ExportSettings.path`). */
const VIDEO_EXTENSION = ".mp4";
const AUDIO_EXTENSIONS: Readonly<Record<AudioExportFormat, string>> = {
  wav: ".wav",
  mp3: ".mp3",
  aac: ".m4a",
};
const STILL_EXTENSIONS: Readonly<Record<StillFormat, string>> = { png: ".png", jpeg: ".jpg" };

/** Everything the export dialog edits. Text fields keep the raw text the user typed. */
export type ExportForm = {
  kind: ExportKind;
  /** File name without the folder; the target's extension is added when it does not end in it. */
  name: string;
  folder: string;
  /** The preset picked last; the shown label is derived (`presetLabel`). Video only. */
  preset: ExportPresetId;
  video: VideoChoice;
  /** Custom bitrate in Mbps, used when `video.quality` is `custom`. */
  customMbps: string;
  audioFormat: AudioExportFormat;
  stillFormat: StillFormat;
  /** The frame to export as an image: the playhead when the dialog opened. */
  stillTime: Time;
};

/** The parts of the form that pick the output file's extension. */
export type TargetChoice = Pick<ExportForm, "kind" | "audioFormat" | "stillFormat">;

export const RESOLUTIONS: readonly ExportResolution[] = [
  "project",
  "p480",
  "p720",
  "p1080",
  "p1440",
  "p2160",
];

export const QUALITIES: readonly VideoChoice["quality"][] = ["low", "recommended", "high", "custom"];

/** The fixed export rates (export.md §4.1); the project rate is offered as well when ≤ 60 fps. */
const FIXED_RATES: readonly FrameRate[] = [24, 25, 30, 50, 60].map((fps) => ({ num: fps, den: 1 }));

const MAX_PROJECT_RATE: FrameRate = { num: 60, den: 1 };

/** The custom bitrate field starts at the 1080p30 recommendation. */
const DEFAULT_CUSTOM_MBPS = "12";

/**
 * The form when the dialog opens: `kind` (a video unless the caller says otherwise) with the
 * canvas's preset, WAV and PNG as the audio and image formats, and `stillTime` (the playhead).
 */
export function initialForm(
  projectName: string,
  settings: ProjectSettings,
  folder: string,
  stillTime: Time = 0,
  kind: ExportKind = "video",
): ExportForm {
  const preset = defaultPreset(settings);
  return {
    kind,
    name: safeFileStem(projectName, t.file.untitled),
    folder,
    preset,
    video: PRESETS[preset],
    customMbps: DEFAULT_CUSTOM_MBPS,
    audioFormat: "wav",
    stillFormat: "png",
    stillTime,
  };
}

/** The form after picking a preset: its video settings; name, folder and custom text stay. */
export function applyPreset(form: ExportForm, preset: ExportPresetId): ExportForm {
  return { ...form, preset, video: PRESETS[preset] };
}

/** The extension the output file gets: `.mp4`, `.wav` / `.mp3` / `.m4a` or `.png` / `.jpg`. */
export function targetExtension(target: TargetChoice): string {
  switch (target.kind) {
    case "video":
      return VIDEO_EXTENSION;
    case "audio":
      return AUDIO_EXTENSIONS[target.audioFormat];
    case "still":
      return STILL_EXTENSIONS[target.stillFormat];
  }
}

/** Video and audio exports take the one export slot; a still never waits for it (export.md §10.2). */
export function usesExportSlot(kind: ExportKind): boolean {
  return kind !== "still";
}

/**
 * The form after picking another target or format. A name that ends in the old target's extension
 * gets the new one, so switching does not leave `Trip.mp4.wav`; any other name stays as typed.
 */
export function withTarget(form: ExportForm, change: Partial<TargetChoice>): ExportForm {
  const next = { ...form, ...change };
  const from = targetExtension(form);
  const to = targetExtension(next);
  const name = form.name.trimEnd();
  if (from !== to && name.length > from.length && name.toLowerCase().endsWith(from)) {
    next.name = name.slice(0, -from.length) + to;
  }
  return next;
}

/** What "Project" means for the frame rate: the project rate, or 60 fps above that (§4.1). */
export function projectExportRate(projectRate: FrameRate): FrameRate {
  return projectRate.num > 60 * projectRate.den ? MAX_PROJECT_RATE : projectRate;
}

/** The explicit rates to offer next to "Project"; the one "Project" already means is left out. */
export function fixedRateOptions(projectRate: FrameRate): readonly FrameRate[] {
  const project = projectExportRate(projectRate);
  return FIXED_RATES.filter((rate) => !sameFrameRate(rate, project));
}

/** Stable `<select>` value of a frame-rate choice. */
export function frameRateValue(rate: FrameRate | null): string {
  return rate === null ? "project" : `${rate.num}/${rate.den}`;
}

export function parseFrameRateValue(value: string): FrameRate | null {
  const match = /^(\d+)\/(\d+)$/.exec(value);
  return match ? { num: Number(match[1]), den: Number(match[2]) } : null;
}

/** The encoders of `codec` that this machine's probe found usable, in priority order. */
export function availableEncoders(caps: ExportCapabilities | null, codec: VideoCodec): EncoderKind[] {
  return (caps?.encoders ?? []).filter((e) => e.codec === codec && e.available).map((e) => e.encoder);
}

/** HEVC is offered only with a hardware HEVC encoder, so only after the probe found one. */
export function hevcAvailable(caps: ExportCapabilities | null): boolean {
  return availableEncoders(caps, "hevc").length > 0;
}

/** The choice after switching the codec: an encoder that cannot do the new codec goes back to automatic. */
export function withCodec(
  choice: VideoChoice,
  codec: VideoCodec,
  caps: ExportCapabilities | null,
): VideoChoice {
  const encoder =
    choice.encoder !== null && availableEncoders(caps, codec).includes(choice.encoder)
      ? choice.encoder
      : null;
  return { ...choice, codec, encoder };
}

/** A custom bitrate typed in Mbps (`,` or `.` as the decimal mark) → whole kbps, or `null`. */
export function parseMbps(text: string): number | null {
  const normalized = text.trim().replace(",", ".");
  if (!/^\d+(\.\d+)?$/.test(normalized)) return null;
  const kbps = Math.round(Number(normalized) * 1000);
  return kbps > 0 ? kbps : null;
}

/**
 * The output file name: `extension` is added unless the name already ends in it (any case). A name
 * with another extension keeps it as part of the name (`Trip 2026.11.27.mp4`), which Rust accepts.
 */
export function exportFileName(name: string, extension = VIDEO_EXTENSION): string {
  const trimmed = name.trim();
  return trimmed.toLowerCase().endsWith(extension) ? trimmed : `${trimmed}${extension}`;
}

/** Folder + file name as one Windows path. Separators at the end of the folder are not doubled. */
export function joinExportPath(folder: string, name: string, extension = VIDEO_EXTENSION): string {
  const dir = folder.trim().replace(/[\\/]+$/, "");
  return `${dir}\\${exportFileName(name, extension)}`;
}

/** A field that must be fixed before Rust is asked. */
export type FormError = "name" | "folder" | "bitrate";

export type ExportRequest =
  { ok: true; settings: ExportSettings_Deserialize } | { ok: false; error: FormError };

/** The `checkExport` / `startExport` settings for the form, or the first field to fix. */
export function buildRequest(form: ExportForm): ExportRequest {
  if (form.name.trim() === "") return { ok: false, error: "name" };
  if (form.folder.trim() === "") return { ok: false, error: "folder" };
  const target = buildTarget(form);
  if (target === null) return { ok: false, error: "bitrate" };
  return {
    ok: true,
    settings: { path: joinExportPath(form.folder, form.name, targetExtension(form)), target },
  };
}

/** The target of the form; `null` when the custom bitrate cannot be read. */
function buildTarget(form: ExportForm): ExportTarget_Deserialize | null {
  switch (form.kind) {
    case "audio":
      return { kind: "audio", format: form.audioFormat };
    case "still":
      return { kind: "still", format: form.stillFormat, time: form.stillTime };
    case "video": {
      const { codec, resolution, frameRate, quality, encoder } = form.video;
      let kbps = 0;
      if (quality === "custom") {
        const parsed = parseMbps(form.customMbps);
        if (parsed === null) return null;
        kbps = parsed;
      }
      return {
        kind: "video",
        settings: {
          codec,
          resolution,
          frameRate,
          quality: quality === "custom" ? { kind: "custom", kbps } : { kind: quality },
          encoder,
        },
      };
    }
  }
}
