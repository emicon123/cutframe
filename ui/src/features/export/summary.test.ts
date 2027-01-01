import { describe, expect, it } from "vitest";

import type { ExportCheck, ExportIssue, ExportTarget_Deserialize, VideoCodec } from "@/bindings";
import { t } from "@/i18n";
import { FLICKS_PER_SECOND } from "@/lib/time";

import { formatBitrate, freeSpaceText, isBlocking, issueText, issueViews, summaryLine } from "./summary";

const check = (overrides: Partial<ExportCheck> = {}): ExportCheck => ({
  width: 1920,
  height: 1080,
  frameRate: { num: 30, den: 1 },
  duration: 42 * FLICKS_PER_SECOND,
  frames: 1260,
  videoKbps: 12000,
  audioKbps: 384,
  sampleRate: 48000,
  estimatedBytes: "67600000",
  freeBytes: "228000000000",
  encoder: "nvenc",
  issues: [],
  canStart: true,
  ...overrides,
});

const names: Record<string, string> = { v: "beach.mp4", a: "song.flac" };
const fps30 = { num: 30, den: 1 };
const mediaName = (id: string) => names[id] ?? "?";

describe("formatBitrate", () => {
  it("shows kbps below 1 Mbps and Mbps with at most one decimal above", () => {
    expect(formatBitrate(384)).toBe("384 kbps");
    expect(formatBitrate(12000)).toBe("12 Mbps");
    expect(formatBitrate(67500)).toBe("67.5 Mbps");
    expect(formatBitrate(7040)).toBe("7 Mbps");
    expect(formatBitrate(1000)).toBe("1 Mbps");
  });
});

const video = (codec: VideoCodec): ExportTarget_Deserialize => ({
  kind: "video",
  settings: { codec, resolution: "p1080", frameRate: null, quality: { kind: "recommended" }, encoder: null },
});

describe("summaryLine", () => {
  const canvas = { width: 1920, height: 1080 };

  it("joins length, size, rate, codec and bitrates and the estimated file size", () => {
    expect(summaryLine(check(), video("h264"), canvas)).toBe(
      "0:42 · 1920 × 1080 · 30 fps · H.264 12 Mbps · AAC 384 kbps · about 64.4 MB",
    );
  });

  it("says upscaled when the output is larger than the canvas", () => {
    const line = summaryLine(check({ width: 3840, height: 2160, videoKbps: 67500 }), video("hevc"), canvas);
    expect(line).toContain("HEVC 67.5 Mbps");
    expect(line.endsWith(` · ${t.export.summary.upscaled}`)).toBe(true);
    expect(summaryLine(check({ width: 1280, height: 720 }), video("h264"), canvas)).not.toContain(
      t.export.summary.upscaled,
    );
  });

  it("shows length, format, bitrate and size for the audio only", () => {
    const audio = check({
      width: 0,
      height: 0,
      frames: 0,
      videoKbps: 0,
      audioKbps: 320,
      estimatedBytes: "1680000",
    });
    expect(summaryLine(audio, { kind: "audio", format: "mp3" }, canvas)).toBe(
      "0:42 · MP3 · 320 kbps · about 1.6 MB",
    );
    expect(summaryLine({ ...audio, audioKbps: 1536 }, { kind: "audio", format: "wav" }, canvas)).toBe(
      "0:42 · WAV · 1.5 Mbps · about 1.6 MB",
    );
  });

  it("shows the frame Rust exports, the canvas size and the format for a still, never a size estimate", () => {
    const frame = check({
      duration: 0,
      frames: 1,
      videoKbps: 0,
      audioKbps: 0,
      estimatedBytes: "6220800",
      // The start of the frame that contains the requested time: 12 s + 3 frames at 30 fps.
      stillTime: 12 * FLICKS_PER_SECOND + 3 * (FLICKS_PER_SECOND / 30),
    });
    const line = summaryLine(
      frame,
      { kind: "still", format: "png", time: 12 * FLICKS_PER_SECOND + 100_000_000 },
      canvas,
    );
    expect(line).toBe(`${t.export.summary.frameAt("00:00:12:03")} · 1920 × 1080 · PNG`);
    expect(line).not.toContain("MB");
    // Without Rust's time (an empty timeline) the requested one is shown.
    expect(
      summaryLine(
        { ...frame, stillTime: null },
        { kind: "still", format: "jpeg", time: FLICKS_PER_SECOND },
        canvas,
      ),
    ).toBe(`${t.export.summary.frameAt("00:00:01:00")} · 1920 × 1080 · JPEG`);
  });

  it("shows the free space when Rust knows it", () => {
    expect(freeSpaceText(check())).toBe("212.3 GB free on this drive");
    expect(freeSpaceText(check({ freeBytes: null }))).toBeNull();
  });
});

describe("issues", () => {
  const all: ExportIssue[] = [
    { kind: "emptyTimeline" },
    { kind: "invalidPath" },
    { kind: "folderMissing" },
    { kind: "outputIsSource", media: "v" },
    { kind: "mediaOffline", media: "a" },
    { kind: "codecUnavailable" },
    { kind: "fileLocked" },
    { kind: "fileExists" },
    { kind: "lowDiskSpace" },
    { kind: "invalidRange" },
    { kind: "coverMissing" },
    { kind: "cutoutNotReady", clip: "c" },
    { kind: "frameRateDiffers", footage: { num: 25, den: 1 } },
  ];

  it("words every issue, naming the media from the project", () => {
    for (const issue of all) expect(issueText(issue, fps30, mediaName)).not.toBe("");
    expect(issueText({ kind: "mediaOffline", media: "a" }, fps30, mediaName)).toBe(
      t.export.issues.mediaOffline("song.flac"),
    );
    expect(issueText({ kind: "outputIsSource", media: "v" }, fps30, mediaName)).toContain("beach.mp4");
    expect(issueText({ kind: "fileLocked" }, fps30, mediaName)).toBe(t.export.issues.fileLocked);
    expect(issueText({ kind: "invalidRange" }, fps30, mediaName)).toBe(t.export.issues.invalidRange);
    expect(issueText({ kind: "coverMissing" }, fps30, mediaName)).toBe(t.export.issues.coverMissing);
  });

  it("names the clip of a cutout that is not ready, if it is in the open timeline", () => {
    const issue: ExportIssue = { kind: "cutoutNotReady", clip: "c" };
    const texts = t.export.issues;
    expect(issueText(issue, fps30, mediaName, () => "Beach")).toBe(texts.cutoutNotReady("Beach"));
    expect(issueText(issue, fps30, mediaName, () => null)).toBe(texts.cutoutNotReady(null));
  });

  it("blocks on everything but an existing file, low disk space and footage of another rate", () => {
    expect(all.filter((i) => !isBlocking(i)).map((i) => i.kind)).toEqual([
      "fileExists",
      "lowDiskSpace",
      "frameRateDiffers",
    ]);
  });

  it("compares the footage with the rate of this export, not of the project", () => {
    const [view] = issueViews(
      check({
        frameRate: { num: 60, den: 1 },
        issues: [{ kind: "frameRateDiffers", footage: { num: 25, den: 1 } }],
      }),
      "youtube1080",
      mediaName,
    );
    expect(view).toMatchObject({
      tone: "warning",
      text: t.export.issues.frameRateDiffers("25 fps", "60 fps"),
    });
  });

  it("lists blockers first and offers relink for offline media", () => {
    const views = issueViews(
      check({ issues: [{ kind: "lowDiskSpace" }, { kind: "mediaOffline", media: "a" }], canStart: false }),
      "youtube1080",
      mediaName,
    );
    expect(views.map((v) => [v.tone, v.relink])).toEqual([
      ["error", "a"],
      ["warning", undefined],
    ]);
  });

  it("warns about Shorts that are not vertical or longer than 3 minutes", () => {
    const shorts = (c: ExportCheck) => issueViews(c, "shorts", mediaName).map((v) => v.key);
    expect(shorts(check({ width: 1080, height: 1920 }))).toEqual([]);
    expect(shorts(check())).toEqual(["shortsNotVertical"]);
    expect(shorts(check({ width: 1080, height: 1920, duration: 181 * FLICKS_PER_SECOND }))).toEqual([
      "shortsTooLong",
    ]);
    expect(issueViews(check({ duration: 600 * FLICKS_PER_SECOND }), "youtube1080", mediaName)).toEqual([]);
    // Audio and stills have no preset, so no Shorts rules.
    expect(
      issueViews(check({ width: 0, height: 0, duration: 600 * FLICKS_PER_SECOND }), null, mediaName),
    ).toEqual([]);
  });
});
