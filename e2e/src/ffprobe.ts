/**
 * Probes exported files with the pinned `ffprobe` from `.ffmpeg/bin` (`pnpm setup:ffmpeg`).
 */
import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";

import { FFPROBE, FFMPEG } from "./paths.ts";
import type { Frame } from "./preview.ts";

export type ProbeStream = {
  index: number;
  codec_type: "video" | "audio" | "subtitle" | "data";
  codec_name: string;
  width?: number;
  height?: number;
  pix_fmt?: string;
  avg_frame_rate?: string;
  r_frame_rate?: string;
  sample_rate?: string;
  channels?: number;
  duration?: string;
  nb_frames?: string;
};

export type Probe = {
  streams: ProbeStream[];
  format: { format_name: string; duration: string; size: string; bit_rate?: string };
};

export function ffprobe(file: string): Probe {
  if (!existsSync(FFPROBE)) throw new Error(`${FFPROBE} is missing: run \`pnpm setup:ffmpeg\``);
  const out = execFileSync(
    FFPROBE,
    ["-v", "error", "-print_format", "json", "-show_format", "-show_streams", file],
    {
      encoding: "utf8",
    },
  );
  return JSON.parse(out) as Probe;
}

/** `"30000/1001"` → 29.97. */
export function rate(value: string | undefined): number {
  const [num, den] = (value ?? "0/1").split("/").map(Number);
  return den ? (num ?? 0) / den : 0;
}

/**
 * The first decoded frame of `file`, packed RGBA8, for checking what an export actually contains
 * (an e2e stand-in for a golden still). `filter` is an FFmpeg filter chain that keeps the size.
 */
export function firstFrame(file: string, filter = "null"): Frame {
  const video = ffprobe(file).streams.find((stream) => stream.codec_type === "video");
  const width = video?.width ?? 0;
  const height = video?.height ?? 0;
  if (!width || !height) throw new Error(`${file} has no video stream`);
  if (!existsSync(FFMPEG)) throw new Error(`${FFMPEG} is missing: run \`pnpm setup:ffmpeg\``);
  const rgba = execFileSync(
    FFMPEG,
    ["-v", "error", "-i", file, "-vf", filter, "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "-"],
    { maxBuffer: width * height * 4 + 1024 * 1024 },
  );
  return { width, height, rgba };
}
