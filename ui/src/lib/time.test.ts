import { describe, expect, it } from "vitest";

import {
  FLICKS_PER_SECOND,
  formatClipDuration,
  formatTenths,
  formatDuration,
  formatFrameRate,
  formatTimecode,
  frameDuration,
  parseDuration,
  parseTimecode,
} from "./time";

const fps30 = { num: 30, den: 1 };
const ntsc = { num: 30000, den: 1001 };

describe("frameDuration", () => {
  it("is an exact integer for NTSC rates", () => {
    expect(Number.isInteger(frameDuration(ntsc))).toBe(true);
    expect(frameDuration(fps30)).toBe(FLICKS_PER_SECOND / 30);
  });
});

describe("formatTimecode", () => {
  it("formats zero and negative times", () => {
    expect(formatTimecode(0, fps30)).toBe("00:00:00:00");
    expect(formatTimecode(-5, fps30)).toBe("00:00:00:00");
  });

  it("formats hours, minutes, seconds and frames", () => {
    const t = (3600 + 2 * 60 + 3) * FLICKS_PER_SECOND + 4 * frameDuration(fps30);
    expect(formatTimecode(t, fps30)).toBe("01:02:03:04");
  });

  it("floors to the frame containing the time", () => {
    expect(formatTimecode(frameDuration(fps30) - 1, fps30)).toBe("00:00:00:00");
  });

  it("counts NTSC frames non-drop", () => {
    expect(formatTimecode(30 * frameDuration(ntsc), ntsc)).toBe("00:00:01:00");
  });
});

describe("formatFrameRate", () => {
  it("shows integer and fractional rates", () => {
    expect(formatFrameRate(fps30)).toBe("30 fps");
    expect(formatFrameRate(ntsc)).toBe("29.970 fps");
  });
});

describe("parseDuration", () => {
  it("parses full, shortened and bare timecodes into whole frames", () => {
    const frame = frameDuration(fps30);
    expect(parseDuration("01:02:03:04", fps30)).toBe((3600 + 2 * 60 + 3) * FLICKS_PER_SECOND + 4 * frame);
    expect(parseDuration("02:03:04", fps30)).toBe((2 * 60 + 3) * FLICKS_PER_SECOND + 4 * frame);
    expect(parseDuration("03:04", fps30)).toBe(3 * FLICKS_PER_SECOND + 4 * frame);
    expect(parseDuration("4.5", fps30)).toBe(4.5 * FLICKS_PER_SECOND);
    expect(parseDuration("4,5", fps30)).toBe(4.5 * FLICKS_PER_SECOND);
  });

  it("rounds a bare seconds value to the nearest frame", () => {
    const frame = frameDuration(fps30);
    expect(parseDuration("1.01", fps30)).toBe(Math.round((1.01 * FLICKS_PER_SECOND) / frame) * frame);
  });

  it("rejects empty, malformed and out-of-range input", () => {
    expect(parseDuration("", fps30)).toBeNull();
    expect(parseDuration("abc", fps30)).toBeNull();
    expect(parseDuration("-1", fps30)).toBeNull();
    expect(parseDuration("1:2:3:4:5", fps30)).toBeNull();
    expect(parseDuration("00:00:60:00", fps30)).toBeNull();
    expect(parseDuration("00:00:00:30", fps30)).toBeNull();
  });

  it("round-trips with formatTimecode", () => {
    const time = (1 * 60 + 2) * FLICKS_PER_SECOND + 3 * frameDuration(fps30);
    expect(parseDuration(formatTimecode(time, fps30), fps30)).toBe(time);
  });
});

describe("formatDuration", () => {
  it("formats minutes and seconds below one hour", () => {
    expect(formatDuration(0)).toBe("0:00");
    expect(formatDuration(-1)).toBe("0:00");
    expect(formatDuration(65 * FLICKS_PER_SECOND)).toBe("1:05");
  });

  it("adds hours from one hour", () => {
    expect(formatDuration((3600 + 2 * 60 + 3) * FLICKS_PER_SECOND)).toBe("1:02:03");
  });

  it("rounds to the nearest second", () => {
    expect(formatDuration(FLICKS_PER_SECOND * 10 + FLICKS_PER_SECOND / 2)).toBe("0:11");
    expect(formatDuration(FLICKS_PER_SECOND * 10 + 1)).toBe("0:10");
  });
});

describe("formatClipDuration", () => {
  it("shows tenths of a second below one minute, truncated", () => {
    expect(formatClipDuration(0)).toBe("0.0s");
    expect(formatClipDuration(4.25 * FLICKS_PER_SECOND)).toBe("4.2s");
    expect(formatClipDuration(59.99 * FLICKS_PER_SECOND)).toBe("59.9s");
  });

  it("switches to minutes and seconds from one minute", () => {
    expect(formatClipDuration(60 * FLICKS_PER_SECOND)).toBe("1:00");
    expect(formatClipDuration(65.9 * FLICKS_PER_SECOND)).toBe("1:05");
  });
});

describe("parseTimecode", () => {
  const rates = [{ num: 24, den: 1 }, { num: 25, den: 1 }, ntsc, fps30, { num: 60, den: 1 }];

  it("round-trips formatTimecode on the frame grid", () => {
    for (const rate of rates) {
      for (const frames of [0, 1, 29, 1799, 54_321, 3_600 * 60 + 7]) {
        const time = frames * frameDuration(rate);
        expect(parseTimecode(formatTimecode(time, rate), rate)).toBe(time);
      }
    }
  });

  it("reads shorter forms from the right and other separators", () => {
    const f = frameDuration(fps30);
    expect(parseTimecode("12", fps30)).toBe(12 * f);
    expect(parseTimecode("01:02", fps30)).toBe(32 * f);
    expect(parseTimecode(" 1:00:00 ", fps30)).toBe(60 * FLICKS_PER_SECOND);
    expect(parseTimecode("00;00;01;15", fps30)).toBe(45 * f);
    expect(parseTimecode("00.00.01.15", fps30)).toBe(45 * f);
    expect(parseTimecode("90:00", fps30)).toBe(2700 * f);
  });

  it("rejects junk and out-of-range fields", () => {
    for (const text of [
      "",
      "abc",
      "1:2:3:4:5",
      "00:00:00:30",
      "00:60:00",
      "00:00:60:00",
      "-1",
      "1::2",
      "1.5e3",
    ]) {
      expect(parseTimecode(text, fps30)).toBeNull();
    }
    expect(parseTimecode("00:00:00:29", ntsc)).toBe(29 * frameDuration(ntsc));
    expect(parseTimecode("99999999999:00:00:00", fps30)).toBeNull();
  });
});

describe("formatTenths", () => {
  it("shows minutes, seconds and the tenth, truncated", () => {
    expect(formatTenths(0)).toBe("0:00.0");
    expect(formatTenths(FLICKS_PER_SECOND * 1.25)).toBe("0:01.2");
    expect(formatTenths(FLICKS_PER_SECOND * 65.5)).toBe("1:05.5");
    expect(formatTenths(FLICKS_PER_SECOND * 3725)).toBe("1:02:05.0");
  });
});
