import type {
  ClipId,
  ExportCheck,
  ExportIssue,
  ExportTarget_Deserialize,
  FrameRate,
  MediaId,
} from "@/bindings";
import { formatBytes } from "@/features/preferences/preferences";
import { t } from "@/i18n";
import { FLICKS_PER_SECOND, formatDuration, formatFrameRate, formatTimecode } from "@/lib/time";

import type { PresetValue } from "./presets";

/** YouTube publishes longer uploads as regular videos, not Shorts. */
export const SHORTS_MAX_DURATION = 180 * FLICKS_PER_SECOND;

/** A bitrate for display: `384 kbps`, `12 Mbps`, `67.5 Mbps`. */
export function formatBitrate(kbps: number): string {
  if (kbps < 1000) return t.export.units.kbps(String(kbps));
  return t.export.units.mbps(String(Math.round(kbps / 100) / 10));
}

/**
 * The summary line per target, all numbers from `checkExport`:
 * - video: `0:42 · 1920 × 1080 · 30 fps · H.264 12 Mbps · AAC 384 kbps · about 64.5 MB`, with
 *   "upscaled" when the output is larger than the canvas;
 * - audio: `0:42 · MP3 · 320 kbps · about 1.7 MB`;
 * - still: `Frame at 00:00:12:03 · 1920 × 1080 · PNG` (no size: Rust's is only an upper bound).
 */
export function summaryLine(
  check: ExportCheck,
  target: ExportTarget_Deserialize,
  canvas: { width: number; height: number },
): string {
  const s = t.export.summary;
  const estimate = s.estimate(formatBytes(check.estimatedBytes));
  let parts: string[];
  switch (target.kind) {
    case "audio":
      parts = [
        formatDuration(check.duration),
        t.export.audioFormats[target.format],
        formatBitrate(check.audioKbps),
        estimate,
      ];
      break;
    case "still":
      parts = [
        s.frameAt(formatTimecode(check.stillTime ?? target.time, check.frameRate)),
        s.size(check.width, check.height),
        t.export.stillFormats[target.format],
      ];
      break;
    case "video":
      parts = [
        formatDuration(check.duration),
        s.size(check.width, check.height),
        formatFrameRate(check.frameRate),
        s.video(t.export.codecs[target.settings.codec], formatBitrate(check.videoKbps)),
        s.audio(formatBitrate(check.audioKbps)),
        estimate,
      ];
      if (check.width * check.height > canvas.width * canvas.height) parts.push(s.upscaled);
      break;
  }
  return parts.join(s.separator);
}

/** "212.4 GB free on this drive", or `null` when Rust could not tell. */
export function freeSpaceText(check: ExportCheck): string | null {
  const free = check.freeBytes ?? null;
  return free === null ? null : t.export.summary.free(formatBytes(free));
}

/** One line under the summary: a blocker, a warning or a note. */
export type IssueView = {
  key: string;
  tone: "error" | "warning";
  text: string;
  /** A missing source the user can relink from here. */
  relink?: MediaId;
};

const WARNINGS: ReadonlySet<ExportIssue["kind"]> = new Set([
  "fileExists",
  "lowDiskSpace",
  "frameRateDiffers",
]);

/** `fileExists` (asks first), `lowDiskSpace` and `frameRateDiffers` are warnings; every other issue blocks. */
export function isBlocking(issue: ExportIssue): boolean {
  return !WARNINGS.has(issue.kind);
}

/**
 * Readable text of an issue of an export at `exportRate`; `mediaName` names a media id from the project, `clipName` a clip, or gives
 * `null` for one that is not in the open timeline.
 */
export function issueText(
  issue: ExportIssue,
  exportRate: FrameRate,
  mediaName: (id: MediaId) => string,
  clipName: (id: ClipId) => string | null = () => null,
): string {
  const texts = t.export.issues;
  switch (issue.kind) {
    case "outputIsSource":
      return texts.outputIsSource(mediaName(issue.media));
    case "mediaOffline":
      return texts.mediaOffline(mediaName(issue.media));
    case "cutoutNotReady":
      return texts.cutoutNotReady(clipName(issue.clip));
    case "facesNotReady":
      return texts.facesNotReady(clipName(issue.clip));
    case "frameRateDiffers":
      return texts.frameRateDiffers(formatFrameRate(issue.footage), formatFrameRate(exportRate));
    default:
      return texts[issue.kind];
  }
}

/**
 * Everything to list under the summary, blockers first: Rust's issues, and the Shorts rules the
 * UI applies to the returned size and duration (vertical, at most 3 minutes). `preset` is `null`
 * for audio and stills, which have no preset.
 */
export function issueViews(
  check: ExportCheck,
  preset: PresetValue | null,
  mediaName: (id: MediaId) => string,
  clipName?: (id: ClipId) => string | null,
): IssueView[] {
  const views: IssueView[] = check.issues.map((issue, index) => ({
    key: `${issue.kind}-${index}`,
    tone: isBlocking(issue) ? "error" : "warning",
    text: issueText(issue, check.frameRate, mediaName, clipName),
    ...(issue.kind === "mediaOffline" ? { relink: issue.media } : {}),
  }));
  if (preset === "shorts") {
    if (check.width > check.height) {
      views.push({ key: "shortsNotVertical", tone: "warning", text: t.export.issues.shortsNotVertical });
    }
    if (check.duration > SHORTS_MAX_DURATION) {
      views.push({ key: "shortsTooLong", tone: "warning", text: t.export.issues.shortsTooLong });
    }
  }
  return views.sort((a, b) => Number(a.tone === "warning") - Number(b.tone === "warning"));
}
