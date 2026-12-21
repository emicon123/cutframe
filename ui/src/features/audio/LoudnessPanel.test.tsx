import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { type LoudnessMeasurement, mockCommands } from "@/bindings";
import { projectState } from "@/features/inspector/testProject";
import { t } from "@/i18n";
import { jobResults } from "@/ipc/jobResults";
import { useProjectStore } from "@/stores/projectStore";

import { loudnessProgress, rememberLoudnessReport, toMeasurement, useLoudnessStore } from "./loudness";
import { LoudnessPanel } from "./LoudnessPanel";
import { LimiterSwitch } from "./MasterStrip";

const QUIET: LoudnessMeasurement = {
  integrated: -20,
  range: 5,
  truePeak: -6,
  maxMomentary: -12,
  maxShortTerm: -15,
  target: -14,
  suggestedMasterVolume: 2,
  revision: 3,
};

let calls: [string, unknown][];
const flush = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));

beforeEach(() => {
  calls = [];
  useLoudnessStore.setState({ live: null, job: null, result: null, failed: false });
  useProjectStore.setState({ state: projectState([], 3) });
  mockCommands({
    measureLoudness: () => (calls.push(["measureLoudness", null]), "job-1"),
    setMasterVolume: (args) => (calls.push(["setMasterVolume", args]), null),
    setMasterLimiter: (args) => (calls.push(["setMasterLimiter", args]), null),
  });
});

afterEach(() => {
  useProjectStore.setState({ state: null });
});

describe("LoudnessPanel", () => {
  it("shows the live values, a dash before any audio and a red true peak above −1 dBTP", () => {
    render(<LoudnessPanel />);
    expect(screen.getAllByText(t.loudness.lufs(t.loudness.none))).toHaveLength(3);
    act(() =>
      useLoudnessStore.setState({
        live: { momentary: -10, shortTerm: -12.34, integrated: -14, truePeak: -0.5 },
      }),
    );
    expect(screen.getByText(t.loudness.lufs("−12.3"))).toBeTruthy();
    const peak = screen.getByTestId("loudness-live-true-peak");
    expect(peak.textContent).toBe(t.loudness.dbtp("−0.5"));
    expect(peak.className).toContain("text-destructive");
  });

  it("measures, shows progress, then the verdict; Set master sends one commit", async () => {
    render(<LoudnessPanel />);
    fireEvent.click(screen.getByRole("button", { name: t.loudness.measure }));
    await flush();
    expect(calls).toEqual([["measureLoudness", null]]);
    act(() => loudnessProgress({ jobId: "job-1", stage: "measuringLoudness", progress: 0.42 }));
    expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe("42");

    rememberLoudnessReport({ jobId: "job-1", measurement: QUIET });
    jobResults.finished({ jobId: "job-1", result: { Ok: null } });
    await flush();
    expect(screen.getByTestId("loudness-verdict").textContent).toBe(t.loudness.quieter("6.0"));
    expect(screen.getByTestId("loudness-hard-limiting")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: t.loudness.setMaster }));
    await flush();
    expect(calls.at(-1)).toEqual(["setMasterVolume", { volume: 2, phase: "commit" }]);
  });

  it("marks the result stale when the project changed and hides Set master", () => {
    useLoudnessStore.setState({
      result: {
        project: "p",
        measurement: toMeasurement(QUIET),
      },
    });
    render(<LoudnessPanel />);
    expect(screen.getByTestId("loudness-result").dataset.stale).toBe("false");
    act(() => useProjectStore.setState({ state: projectState([], 4) }));
    expect(screen.getByTestId("loudness-result").dataset.stale).toBe("true");
    expect(screen.getByText(t.loudness.stale)).toBeTruthy();
    expect(screen.queryByRole("button", { name: t.loudness.setMaster })).toBeNull();
    expect(screen.getByRole("button", { name: t.loudness.measureAgain })).toBeTruthy();
  });

  it("hides another project's result", () => {
    useLoudnessStore.setState({
      result: {
        project: "elsewhere",
        measurement: {
          integrated: -14,
          range: 5,
          truePeak: -2,
          target: -14,
          suggestedMasterVolume: null,
          revision: 1,
        },
      },
    });
    render(<LoudnessPanel />);
    expect(screen.queryByTestId("loudness-result")).toBeNull();
    expect(screen.getByRole("button", { name: t.loudness.measure })).toBeTruthy();
  });
});

describe("LimiterSwitch", () => {
  it("shows the project's limiter and toggles it with one command", async () => {
    render(<LimiterSwitch />);
    const box = screen.getByLabelText(t.timeline.limiter);
    expect((box as HTMLInputElement).checked).toBe(true);
    fireEvent.click(box);
    await flush();
    expect(calls).toEqual([["setMasterLimiter", { enabled: false }]]);
  });
});
