import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { type LoudnessMeasurement, mockCommands } from "@/bindings";
import { projectState } from "@/features/inspector/testProject";
import { t } from "@/i18n";
import { jobResults } from "@/ipc/jobResults";
import { useProjectStore } from "@/stores/projectStore";

import {
  applyLevels,
  buttonValue,
  exportLoudnessText,
  finishLoudness,
  formatLoudness,
  formatLufs,
  hardLimiting,
  isOverCeiling,
  loudnessProgress,
  type Measurement,
  measureLoudness,
  rememberLoudnessReport,
  toMeasurement,
  useLoudnessStore,
  verdict,
  verdictText,
} from "./loudness";

const MEASUREMENT: LoudnessMeasurement = {
  integrated: -17.04,
  range: 6.2,
  truePeak: -1.0,
  maxMomentary: -9,
  maxShortTerm: -12,
  target: -14,
  suggestedMasterVolume: 1.42,
  revision: 5,
};

const measured = (overrides: Partial<Measurement> = {}): Measurement => ({
  ...toMeasurement(MEASUREMENT),
  ...overrides,
});

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  useLoudnessStore.setState({ live: null, job: null, result: null, failed: false });
});

afterEach(() => {
  useProjectStore.setState({ state: null });
});

describe("formatting", () => {
  it("writes one decimal with a real minus sign, a dash when not measurable", () => {
    expect(formatLoudness(-15.24)).toBe("−15.2");
    expect(formatLoudness(-0.04)).toBe("0.0");
    expect(formatLoudness(2)).toBe("2.0");
    expect(formatLoudness(null)).toBe(t.loudness.none);
    expect(formatLoudness(undefined)).toBe(t.loudness.none);
    expect(formatLufs(-15.24)).toBe(t.loudness.lufs("−15.2"));
    expect(formatLufs(null)).toBe(t.loudness.lufs(t.loudness.none));
  });

  it("shows short-term while playing (momentary first), the last integrated after Stop", () => {
    const live = { momentary: -12, shortTerm: -15, integrated: -16, truePeak: -2 };
    expect(buttonValue(null, true)).toBeNull();
    expect(buttonValue(live, true)).toBe(-15);
    expect(buttonValue({ ...live, shortTerm: null }, true)).toBe(-12);
    expect(buttonValue(live, false)).toBe(-16);
  });

  it("marks a true peak above the −1 dBTP ceiling", () => {
    expect(isOverCeiling(-0.9)).toBe(true);
    expect(isOverCeiling(-1)).toBe(false);
    expect(isOverCeiling(null)).toBe(false);
  });

  it("words the export line", () => {
    expect(exportLoudnessText(measured({ integrated: -13.84, truePeak: -1 }))).toBe(
      t.export.loudness("−13.8", "−1.0"),
    );
    expect(exportLoudnessText(measured({ integrated: null, truePeak: null }))).toBe(
      t.export.loudness(t.loudness.none, t.loudness.none),
    );
  });
});

describe("verdict", () => {
  it("is on target within 1 LU, louder or quieter beyond it", () => {
    expect(verdict(measured({ integrated: -14.9 }), 5)).toEqual({ kind: "onTarget", db: 0, stale: false });
    expect(verdict(measured({ integrated: -13 }), 5)).toEqual({ kind: "onTarget", db: 0, stale: false });
    const louder = verdict(measured({ integrated: -10.5 }), 5);
    expect(louder.kind).toBe("louder");
    expect(louder.db).toBeCloseTo(3.5);
    expect(verdictText(louder)).toBe(t.loudness.louder("3.5"));
    const quieter = verdict(measured(), 5);
    expect(quieter.kind).toBe("quieter");
    expect(verdictText(quieter)).toBe(t.loudness.quieter("3.0"));
  });

  it("says silence is too quiet to measure", () => {
    const v = verdict(measured({ integrated: null }), 5);
    expect(v.kind).toBe("silent");
    expect(verdictText(v)).toBe(t.loudness.silent);
  });

  it("is stale once the project revision moved past the measurement's", () => {
    expect(verdict(measured(), 5).stale).toBe(false);
    expect(verdict(measured(), 6).stale).toBe(true);
  });

  it("uses −14 LUFS when the measurement carries no target", () => {
    expect(toMeasurement({ ...MEASUREMENT, target: null }).target).toBe(-14);
  });

  it("warns when the suggested master is more than 6 dB louder than the current one", () => {
    expect(hardLimiting(measured({ suggestedMasterVolume: 1.42 }), 1)).toBe(false);
    expect(hardLimiting(measured({ suggestedMasterVolume: 2.5 }), 1)).toBe(true);
    expect(hardLimiting(measured({ suggestedMasterVolume: 2.5 }), 2)).toBe(false);
    expect(hardLimiting(measured({ suggestedMasterVolume: null }), 1)).toBe(false);
  });
});

describe("live reading", () => {
  it("keeps the last reading when an event carries none", () => {
    applyLevels({ loudness: { momentary: -12, shortTerm: -15, integrated: -16, truePeak: -2 } });
    applyLevels({ loudness: null });
    applyLevels({});
    expect(useLoudnessStore.getState().live).toEqual({
      momentary: -12,
      shortTerm: -15,
      integrated: -16,
      truePeak: -2,
    });
    applyLevels({ loudness: { momentary: -20 } });
    expect(useLoudnessStore.getState().live).toEqual({
      momentary: -20,
      shortTerm: null,
      integrated: null,
      truePeak: null,
    });
  });
});

describe("measurement", () => {
  it("follows the job: progress, report, result for this project", async () => {
    useProjectStore.setState({ state: projectState([], 5) });
    mockCommands({ measureLoudness: () => "job-1" });
    await measureLoudness();
    expect(useLoudnessStore.getState().job).toEqual({ id: "job-1", progress: null });
    loudnessProgress({ jobId: "other", stage: "probing", progress: 0.9 });
    loudnessProgress({ jobId: "job-1", stage: "measuringLoudness", progress: 0.25 });
    expect(useLoudnessStore.getState().job?.progress).toBe(0.25);
    rememberLoudnessReport({ jobId: "job-1", measurement: MEASUREMENT });
    jobResults.finished({ jobId: "job-1", result: { Ok: null } });
    await flush();
    expect(useLoudnessStore.getState()).toMatchObject({
      job: null,
      failed: false,
      result: { project: "p", measurement: toMeasurement(MEASUREMENT) },
    });
  });

  it("ignores a superseded job and a cancel, reports a failure", () => {
    useLoudnessStore.setState({ job: { id: "new", progress: null } });
    rememberLoudnessReport({ jobId: "old", measurement: MEASUREMENT });
    finishLoudness("old", "p", { kind: "cancelled", message: "" });
    expect(useLoudnessStore.getState().job?.id).toBe("new");
    expect(useLoudnessStore.getState().result).toBeNull();

    finishLoudness("new", "p", { kind: "cancelled", message: "" });
    expect(useLoudnessStore.getState()).toMatchObject({ job: null, failed: false, result: null });

    useLoudnessStore.setState({ job: { id: "again", progress: 0.5 } });
    finishLoudness("again", "p", { kind: "internal", message: "boom" });
    expect(useLoudnessStore.getState()).toMatchObject({ job: null, failed: true });
  });
});
