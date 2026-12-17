import type { FrameRate } from "@/bindings";

/** Flicks per second; must match `app_core::FLICKS_PER_SECOND`. */
export const FLICKS_PER_SECOND = 705_600_000;

/** Exact duration of one frame in flicks (all supported rates divide evenly). */
export function frameDuration(rate: FrameRate): number {
  return (FLICKS_PER_SECOND * rate.den) / rate.num;
}

/** Seconds typed by the user → flicks, rounded to the nearest flick (time is never stored as seconds). */
export function secondsToFlicks(seconds: number): number {
  return Math.round(seconds * FLICKS_PER_SECOND);
}

/** Display only. Never store the result. */
export function flicksToSeconds(flicks: number): number {
  return flicks / FLICKS_PER_SECOND;
}

/** Non-drop-frame timecode `HH:MM:SS:FF` (NTSC rates use their nominal frame count, e.g. 30). */
export function formatTimecode(flicks: number, rate: FrameRate): string {
  const nominalFps = Math.round(rate.num / rate.den);
  const totalFrames = Math.floor(Math.max(0, flicks) / frameDuration(rate));
  const frames = totalFrames % nominalFps;
  const totalSeconds = Math.floor(totalFrames / nominalFps);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(Math.floor(totalSeconds / 3600))}:${pad(Math.floor(totalSeconds / 60) % 60)}:${pad(totalSeconds % 60)}:${pad(frames)}`;
}

/**
 * A timecode typed by the user → flicks at the start of that frame, or `null` when it cannot be
 * read. Takes what `formatTimecode` writes (`HH:MM:SS:FF`) and shorter forms counted from the right
 * (`SS:FF`, `MM:SS:FF`; a bare number is frames); `;` and `.` also separate. The leading field may
 * be any size, the others must be below 60 (seconds, minutes) or the nominal frame count.
 */
export function parseTimecode(text: string, rate: FrameRate): number | null {
  const trimmed = text.trim();
  if (!/^\d+([:;.]\d+){0,3}$/.test(trimmed)) return null;
  const fields = trimmed.split(/[:;.]/).map(Number).reverse();
  const nominalFps = Math.round(rate.num / rate.den);
  const [frames = 0, seconds = 0, minutes = 0, hours = 0] = fields;
  const limits = [nominalFps, 60, 60];
  for (let i = 0; i < fields.length - 1; i += 1) {
    if ((fields[i] ?? 0) >= (limits[i] ?? Infinity)) return null;
  }
  const totalFrames = ((hours * 60 + minutes) * 60 + seconds) * nominalFps + frames;
  const flicks = totalFrames * frameDuration(rate);
  return Number.isSafeInteger(flicks) ? flicks : null;
}

export function formatFrameRate(rate: FrameRate): string {
  const fps = rate.num / rate.den;
  return Number.isInteger(fps) ? `${fps} fps` : `${fps.toFixed(3)} fps`;
}

/**
 * Parses a length typed by the user (F2.94): `HH:MM:SS:FF`, `MM:SS:FF`, `SS:FF`, or a number of
 * seconds (`4.5`, `4,5`). Returns `null` for anything else, and for a field out of range. The
 * result is rounded to whole frames, the only positions an edit can use.
 */
export function parseDuration(text: string, rate: FrameRate): number | null {
  const trimmed = text.trim();
  if (trimmed === "") return null;
  const frame = frameDuration(rate);
  if (/^\d+(?:[.,]\d+)?$/.test(trimmed)) {
    const seconds = Number(trimmed.replace(",", "."));
    if (!Number.isFinite(seconds) || seconds < 0) return null;
    return Math.round(Math.round((seconds * FLICKS_PER_SECOND) / frame) * frame);
  }
  const parts = trimmed.split(":").map((part) => part.trim());
  if (parts.length < 2 || parts.length > 4 || parts.some((part) => !/^\d+$/.test(part))) return null;
  const nominalFps = Math.round(rate.num / rate.den);
  const frames = Number(parts.pop());
  const seconds = Number(parts.pop());
  const minutes = parts.length > 0 ? Number(parts.pop()) : 0;
  const hours = parts.length > 0 ? Number(parts.pop()) : 0;
  if (frames >= nominalFps || seconds >= 60 || minutes >= 60) return null;
  const totalFrames = ((hours * 60 + minutes) * 60 + seconds) * nominalFps + frames;
  return Math.round(totalFrames * frame);
}

/** A media length for lists: `M:SS`, or `H:MM:SS` from one hour, rounded to the nearest second. */
export function formatDuration(flicks: number): string {
  const totalSeconds = Math.round(Math.max(0, flicks) / FLICKS_PER_SECOND);
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor(totalSeconds / 60) % 60;
  const seconds = String(totalSeconds % 60).padStart(2, "0");
  return hours > 0 ? `${hours}:${String(minutes).padStart(2, "0")}:${seconds}` : `${minutes}:${seconds}`;
}

/**
 * A clip's length on its timeline label: tenths of a second below one minute ("4.2s"), otherwise
 * like `formatDuration` ("1:05"). Truncated, not rounded, so a label never claims more than is there.
 */
export function formatClipDuration(flicks: number): string {
  const tenths = Math.floor((Math.max(0, flicks) * 10) / FLICKS_PER_SECOND);
  if (tenths < 600) return `${(tenths / 10).toFixed(1)}s`;
  return formatDuration(Math.floor(tenths / 10) * FLICKS_PER_SECOND);
}

/**
 * A time in a message, to a tenth of a second: `M:SS.t` ("0:01.2"), or `H:MM:SS.t` from one
 * hour. Truncated like `formatClipDuration`.
 */
export function formatTenths(flicks: number): string {
  const tenths = Math.floor((Math.max(0, flicks) * 10) / FLICKS_PER_SECOND);
  const totalSeconds = Math.floor(tenths / 10);
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor(totalSeconds / 60) % 60;
  const seconds = `${String(totalSeconds % 60).padStart(2, "0")}.${tenths % 10}`;
  return hours > 0 ? `${hours}:${String(minutes).padStart(2, "0")}:${seconds}` : `${minutes}:${seconds}`;
}
