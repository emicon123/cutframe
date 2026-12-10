import { describe, expect, it } from "vitest";

import type { ExportCapabilities, ProjectSettings } from "@/bindings";

import { PRESETS } from "./presets";
import {
  applyPreset,
  availableEncoders,
  applyUserPreset,
  buildRequest,
  coverOfKind,
  customRange,
  inOutRange,
  exportFileName,
  fixedRateOptions,
  frameRateValue,
  hevcAvailable,
  initialForm,
  joinExportPath,
  parseFrameRateValue,
  parseMbps,
  projectExportRate,
  targetExtension,
  usesExportSlot,
  withCodec,
  withTarget,
} from "./settings";

const landscape: ProjectSettings = {
  width: 1920,
  height: 1080,
  frameRate: { num: 30, den: 1 },
  sampleRate: 48000,
};

const caps: ExportCapabilities = {
  probed: true,
  encoders: [
    { codec: "h264", encoder: "nvenc", hardware: true, available: true },
    { codec: "h264", encoder: "qsv", hardware: true, available: false },
    { codec: "h264", encoder: "openH264", hardware: false, available: true },
    { codec: "hevc", encoder: "nvenc", hardware: true, available: true },
    { codec: "hevc", encoder: "qsv", hardware: true, available: false },
  ],
};

describe("initialForm", () => {
  it("names the file after the project and picks the preset from the canvas", () => {
    const form = initialForm('My "trip": day 1.', landscape, "D:\\Videos");
    expect(form).toMatchObject({ name: "My _trip__ day 1", folder: "D:\\Videos", preset: "youtube1080" });
    expect(form.video).toEqual(PRESETS.youtube1080);
    expect(initialForm("x", { ...landscape, width: 1080, height: 1920 }, "").preset).toBe("shorts");
  });

  it("starts as a video unless told otherwise, with the given frame time", () => {
    expect(initialForm("x", landscape, "")).toMatchObject({ kind: "video", stillTime: 0 });
    expect(initialForm("x", landscape, "", 1234, "still")).toMatchObject({ kind: "still", stillTime: 1234 });
  });
});

describe("targets", () => {
  const form = initialForm("Trip", landscape, "D:\\Videos");

  it("gives each target and format its extension", () => {
    expect(targetExtension(form)).toBe(".mp4");
    expect(targetExtension({ ...form, kind: "audio", audioFormat: "wav" })).toBe(".wav");
    expect(targetExtension({ ...form, kind: "audio", audioFormat: "mp3" })).toBe(".mp3");
    expect(targetExtension({ ...form, kind: "audio", audioFormat: "aac" })).toBe(".m4a");
    expect(targetExtension({ ...form, kind: "still", stillFormat: "png" })).toBe(".png");
    expect(targetExtension({ ...form, kind: "still", stillFormat: "jpeg" })).toBe(".jpg");
  });

  it("swaps a typed extension of the old target for the new one and keeps other names", () => {
    const typed = { ...form, name: "Trip.MP4" };
    expect(withTarget(typed, { kind: "audio" }).name).toBe("Trip.wav");
    expect(withTarget(withTarget(typed, { kind: "audio" }), { audioFormat: "aac" }).name).toBe("Trip.m4a");
    expect(withTarget(withTarget(typed, { kind: "still" }), { stillFormat: "jpeg" }).name).toBe("Trip.jpg");
    expect(withTarget(form, { kind: "still" })).toMatchObject({ kind: "still", name: "Trip" });
    expect(withTarget({ ...form, name: "Trip 2026.11.27" }, { kind: "audio" }).name).toBe("Trip 2026.11.27");
    // A name that is only the extension stays.
    expect(withTarget({ ...form, name: ".mp4" }, { kind: "audio" }).name).toBe(".mp4");
  });

  it("puts only video and audio in the export slot", () => {
    expect(usesExportSlot("video")).toBe(true);
    expect(usesExportSlot("audio")).toBe(true);
    expect(usesExportSlot("still")).toBe(false);
  });
});

describe("path", () => {
  it("adds .mp4 unless the name ends in it", () => {
    expect(exportFileName("Trip")).toBe("Trip.mp4");
    expect(exportFileName(" Trip.MP4 ")).toBe("Trip.MP4");
    expect(exportFileName("Trip 2026.11.27")).toBe("Trip 2026.11.27.mp4");
  });

  it("joins folder and name without doubling separators", () => {
    expect(joinExportPath("D:\\Videos", "Trip")).toBe("D:\\Videos\\Trip.mp4");
    expect(joinExportPath("D:\\Videos\\", "Trip.mp4")).toBe("D:\\Videos\\Trip.mp4");
    expect(joinExportPath("C:\\", "a")).toBe("C:\\a.mp4");
    expect(joinExportPath("D:/Videos/", "a")).toBe("D:/Videos\\a.mp4");
  });

  it("adds the target's extension unless the name ends in it", () => {
    expect(exportFileName("Mix", ".wav")).toBe("Mix.wav");
    expect(exportFileName("Mix.WAV", ".wav")).toBe("Mix.WAV");
    // Another target's extension is part of the name; Rust would refuse it as the extension.
    expect(exportFileName("Mix.mp4", ".mp3")).toBe("Mix.mp4.mp3");
    expect(joinExportPath("D:\\Pictures\\", "Frame", ".jpg")).toBe("D:\\Pictures\\Frame.jpg");
  });
});

describe("buildRequest", () => {
  const form = initialForm("Trip", landscape, "D:\\Videos");

  it("maps a preset to the settings Rust takes", () => {
    expect(buildRequest(applyPreset(form, "youtube4k"))).toEqual({
      ok: true,
      settings: {
        path: "D:\\Videos\\Trip.mp4",
        target: {
          kind: "video",
          settings: {
            codec: "h264",
            resolution: "p2160",
            frameRate: null,
            quality: { kind: "recommended" },
            encoder: null,
          },
          range: null,
          cover: null,
        },
      },
    });
  });

  it("maps the custom fields, with the bitrate in whole kbps", () => {
    const custom = {
      ...form,
      customMbps: "7,5",
      video: {
        codec: "hevc" as const,
        resolution: "p1440" as const,
        frameRate: { num: 60, den: 1 },
        quality: "custom" as const,
        encoder: "nvenc" as const,
      },
    };
    const request = buildRequest(custom);
    expect(
      request.ok && request.settings.target.kind === "video" && request.settings.target.settings,
    ).toEqual({
      codec: "hevc",
      resolution: "p1440",
      frameRate: { num: 60, den: 1 },
      quality: { kind: "custom", kbps: 7500 },
      encoder: "nvenc",
    });
    expect(buildRequest({ ...custom, video: { ...custom.video, quality: "low" } })).toMatchObject({
      settings: { target: { settings: { quality: { kind: "low" } } } },
    });
  });

  it("maps the audio only and the current frame, with the frame's time", () => {
    expect(buildRequest({ ...form, kind: "audio", audioFormat: "aac" })).toEqual({
      ok: true,
      settings: { path: "D:\\Videos\\Trip.m4a", target: { kind: "audio", format: "aac", range: null } },
    });
    expect(buildRequest({ ...form, kind: "still", stillFormat: "jpeg", stillTime: 8_467_200_000 })).toEqual({
      ok: true,
      settings: {
        path: "D:\\Videos\\Trip.jpg",
        target: { kind: "still", format: "jpeg", time: 8_467_200_000 },
      },
    });
    // The video's custom bitrate text does not matter for the other targets.
    const badBitrate = { ...form, customMbps: "fast", video: { ...form.video, quality: "custom" as const } };
    expect(buildRequest({ ...badBitrate, kind: "audio" }).ok).toBe(true);
    expect(buildRequest({ ...badBitrate, kind: "still" }).ok).toBe(true);
  });

  it("names the field to fix before asking Rust", () => {
    expect(buildRequest({ ...form, name: "  " })).toEqual({ ok: false, error: "name" });
    expect(buildRequest({ ...form, folder: "" })).toEqual({ ok: false, error: "folder" });
    const custom = { ...form, video: { ...form.video, quality: "custom" as const } };
    expect(buildRequest({ ...custom, customMbps: "fast" })).toEqual({ ok: false, error: "bitrate" });
    // Another quality ignores the custom text.
    expect(buildRequest({ ...form, customMbps: "fast" }).ok).toBe(true);
  });
});

describe("parseMbps", () => {
  it("takes dot or comma decimals and rejects anything else", () => {
    expect(parseMbps("12")).toBe(12000);
    expect(parseMbps(" 0.5 ")).toBe(500);
    expect(parseMbps("67,5")).toBe(67500);
    expect(parseMbps("0")).toBeNull();
    expect(parseMbps("-3")).toBeNull();
    expect(parseMbps("1e3")).toBeNull();
    expect(parseMbps("")).toBeNull();
  });
});

describe("frame rates", () => {
  it("offers 24/25/30/50/60 without the one Project already means", () => {
    expect(fixedRateOptions({ num: 30, den: 1 }).map(frameRateValue)).toEqual([
      "24/1",
      "25/1",
      "50/1",
      "60/1",
    ]);
    expect(fixedRateOptions({ num: 30000, den: 1001 })).toHaveLength(5);
  });

  it("caps Project at 60 fps", () => {
    expect(projectExportRate({ num: 120, den: 1 })).toEqual({ num: 60, den: 1 });
    expect(projectExportRate({ num: 30000, den: 1001 })).toEqual({ num: 30000, den: 1001 });
    expect(fixedRateOptions({ num: 120, den: 1 }).map(frameRateValue)).toEqual([
      "24/1",
      "25/1",
      "30/1",
      "50/1",
    ]);
  });

  it("round-trips the select values", () => {
    expect(parseFrameRateValue(frameRateValue(null))).toBeNull();
    expect(parseFrameRateValue(frameRateValue({ num: 25, den: 1 }))).toEqual({ num: 25, den: 1 });
  });
});

describe("encoders", () => {
  it("lists the available encoders of a codec in priority order", () => {
    expect(availableEncoders(caps, "h264")).toEqual(["nvenc", "openH264"]);
    expect(availableEncoders(caps, "hevc")).toEqual(["nvenc"]);
    expect(availableEncoders(null, "h264")).toEqual([]);
  });

  it("offers HEVC only when the probe found a hardware HEVC encoder", () => {
    expect(hevcAvailable(caps)).toBe(true);
    expect(hevcAvailable(null)).toBe(false);
    expect(hevcAvailable({ probed: false, encoders: [] })).toBe(false);
    expect(hevcAvailable({ probed: true, encoders: caps.encoders.filter((e) => e.codec === "h264") })).toBe(
      false,
    );
  });

  it("goes back to automatic when the chosen encoder cannot do the new codec", () => {
    const choice = { ...PRESETS.youtube1080, encoder: "openH264" as const };
    expect(withCodec(choice, "hevc", caps)).toMatchObject({ codec: "hevc", encoder: null });
    expect(withCodec({ ...choice, encoder: "nvenc" }, "hevc", caps)).toMatchObject({
      codec: "hevc",
      encoder: "nvenc",
    });
  });
});

describe("range and cover", () => {
  const form = initialForm("Trip", landscape, "D:\\Videos", 5 * 705_600_000);
  const S = 705_600_000;

  it("start as the whole timeline and no cover", () => {
    expect(form).toMatchObject({ range: { kind: "whole" }, cover: { kind: "none" } });
  });

  it("start a custom range at the playhead, or at 0 from the end", () => {
    expect(customRange(3 * S, 10 * S)).toEqual({ kind: "custom", start: 3 * S, end: 10 * S });
    expect(customRange(10 * S, 10 * S)).toEqual({ kind: "custom", start: 0, end: 10 * S });
    expect(customRange(-1, 10 * S)).toEqual({ kind: "custom", start: 0, end: 10 * S });
  });

  it("take the in/out marks as a range, filling a missing end from the timeline", () => {
    expect(inOutRange({ in: null, out: null }, 10 * S)).toBeNull();
    expect(inOutRange({ in: 2 * S, out: 7 * S }, 10 * S)).toEqual({
      kind: "inOut",
      start: 2 * S,
      end: 7 * S,
    });
    expect(inOutRange({ in: 2 * S, out: null }, 10 * S)).toEqual({
      kind: "inOut",
      start: 2 * S,
      end: 10 * S,
    });
    expect(inOutRange({ in: null, out: 7 * S }, 10 * S)).toEqual({ kind: "inOut", start: 0, end: 7 * S });
  });

  it("pick a cover kind, a frame at the playhead, keeping the current one", () => {
    expect(coverOfKind({ kind: "none" }, "frame", 7)).toEqual({ kind: "frame", time: 7 });
    expect(coverOfKind({ kind: "frame", time: 3 }, "frame", 7)).toEqual({ kind: "frame", time: 3 });
    expect(coverOfKind({ kind: "frame", time: 3 }, "image", 7)).toEqual({ kind: "image", path: "" });
    expect(coverOfKind({ kind: "image", path: "C:\\a.png" }, "none", 7)).toEqual({ kind: "none" });
  });

  it("map a custom range to video and audio targets, never to a still", () => {
    const ranged = { ...form, range: { kind: "custom" as const, start: S, end: 4 * S } };
    expect(buildRequest(ranged)).toMatchObject({
      settings: { target: { kind: "video", range: { start: S, end: 4 * S }, cover: null } },
    });
    expect(buildRequest({ ...ranged, kind: "audio" })).toMatchObject({
      settings: { target: { kind: "audio", range: { start: S, end: 4 * S } } },
    });
    const still = buildRequest({ ...ranged, kind: "still" });
    expect(still.ok && still.settings.target).toEqual({ kind: "still", format: "png", time: 5 * S });
  });

  it("map a frame or image cover for a video only", () => {
    const frame = { ...form, cover: { kind: "frame" as const, time: 2 * S } };
    expect(buildRequest(frame)).toMatchObject({
      settings: { target: { kind: "video", range: null, cover: { kind: "frame", time: 2 * S } } },
    });
    const image = { ...form, cover: { kind: "image" as const, path: "C:\\Covers\\a.png" } };
    expect(buildRequest(image)).toMatchObject({
      settings: { target: { cover: { kind: "image", path: "C:\\Covers\\a.png" } } },
    });
    const audio = buildRequest({ ...frame, kind: "audio" });
    expect(audio.ok && audio.settings.target).toEqual({ kind: "audio", format: "wav", range: null });
  });

  it("ask for an image before checking an image cover", () => {
    const none = { ...form, cover: { kind: "image" as const, path: " " } };
    expect(buildRequest(none)).toEqual({ ok: false, error: "cover" });
    expect(buildRequest({ ...none, kind: "audio" }).ok).toBe(true);
  });
});

describe("applyUserPreset", () => {
  it("takes the saved video fields and bitrate and remembers the pick", () => {
    const form = initialForm("Trip", landscape, "D:\\Videos");
    const choice = { ...PRESETS.youtube1080, quality: "custom" as const };
    const next = applyUserPreset(form, { id: "a", name: "Vlog", choice, customMbps: "7.5" });
    expect(next).toMatchObject({ preset: "user:a", video: choice, customMbps: "7.5", name: "Trip" });
    const kept = applyUserPreset(form, { id: "b", name: "4K", choice: PRESETS.youtube4k, customMbps: null });
    expect(kept.customMbps).toBe(form.customMbps);
  });
});
