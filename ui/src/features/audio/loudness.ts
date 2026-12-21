/**
 * Loudness (design `audio-polish.md` §6.2): the live reading from `audio-levels` (the last one is
 * kept, so after Stop the button shows the integrated loudness of the last play), the whole-timeline
 * measurement (`measureLoudness` → `loudness-report` → `job-finished`) and the pure helpers that
 * format readings and word the verdict against YouTube's target. Rust measures; this only shows.
 */
import { create } from "zustand";

import {
  type AudioLevels,
  commands,
  events,
  type IpcError,
  type JobId,
  type JobProgress_Deserialize,
  type LiveLoudness,
  type LoudnessMeasurement,
  type LoudnessReport,
  type ProjectId,
} from "@/bindings";
import { t } from "@/i18n";
import { logError } from "@/ipc/errors";
import { waitForJob } from "@/ipc/jobResults";
import { useAppStore } from "@/stores/appStore";
import { useProjectStore } from "@/stores/projectStore";

/** YouTube's target, LUFS: only used when a measurement carries none (it is data from Rust). */
export const FALLBACK_TARGET_LUFS = -14;
/** Within this many LU of the target the verdict is "on target" (Rust's suggestion agrees). */
export const ON_TARGET_LU = 1;
/** The limiter's ceiling, dBTP: a true peak above it is shown in red. */
export const TRUE_PEAK_CEILING_DB = -1;
/** A suggested master change above this many dB warns that the limiter will work hard. */
export const HARD_LIMITING_DB = 6;

/** A live reading with every value present (`null` = not measurable yet). */
export type LiveReading = {
  momentary: number | null;
  shortTerm: number | null;
  integrated: number | null;
  truePeak: number | null;
};

/** A whole-render measurement with every value present (`null` = not measurable). */
export type Measurement = {
  integrated: number | null;
  range: number | null;
  truePeak: number | null;
  target: number;
  suggestedMasterVolume: number | null;
  revision: number;
};

export function toLiveReading(live: LiveLoudness): LiveReading {
  return {
    momentary: live.momentary ?? null,
    shortTerm: live.shortTerm ?? null,
    integrated: live.integrated ?? null,
    truePeak: live.truePeak ?? null,
  };
}

export function toMeasurement(m: LoudnessMeasurement): Measurement {
  return {
    integrated: m.integrated ?? null,
    range: m.range ?? null,
    truePeak: m.truePeak ?? null,
    target: m.target ?? FALLBACK_TARGET_LUFS,
    suggestedMasterVolume: m.suggestedMasterVolume ?? null,
    revision: m.revision,
  };
}

// ── Formatting ────────────────────────────────────────────────────────────────────────────────

/** One decimal with a real minus sign ("−15.2", "0.0"); "—" when not measurable. */
export function formatLoudness(value: number | null | undefined): string {
  if (value == null || !Number.isFinite(value)) return t.loudness.none;
  const rounded = Math.round(value * 10) / 10;
  const text = Math.abs(rounded).toFixed(1);
  return rounded < 0 ? `−${text}` : text;
}

/** The button's text: "−15.2 LUFS", or "— LUFS" before any audio. */
export function formatLufs(value: number | null | undefined): string {
  return t.loudness.lufs(formatLoudness(value));
}

/**
 * What the loudness button shows: short-term while playing (momentary until 3 s have played),
 * the integrated loudness of the last play after Stop; `null` before any reading.
 */
export function buttonValue(live: LiveReading | null, playing: boolean): number | null {
  if (!live) return null;
  return playing ? (live.shortTerm ?? live.momentary) : live.integrated;
}

/** Whether a true peak is above the limiter's ceiling (drawn in red). */
export const isOverCeiling = (truePeak: number | null): boolean =>
  truePeak !== null && truePeak > TRUE_PEAK_CEILING_DB;

// ── Verdict ───────────────────────────────────────────────────────────────────────────────────

export type Verdict = {
  kind: "onTarget" | "louder" | "quieter" | "silent";
  /** How far from the target, dB (>= 0); 0 for on target and silent. */
  db: number;
  /** The project changed since the measurement. */
  stale: boolean;
};

/** The measurement against its target, and whether project revision `revision` made it stale. */
export function verdict(measurement: Measurement, revision: number): Verdict {
  const stale = revision > measurement.revision;
  const { integrated, target } = measurement;
  if (integrated === null) return { kind: "silent", db: 0, stale };
  const diff = integrated - target;
  if (Math.abs(diff) <= ON_TARGET_LU) return { kind: "onTarget", db: 0, stale };
  return { kind: diff > 0 ? "louder" : "quieter", db: Math.abs(diff), stale };
}

export function verdictText(v: Verdict): string {
  const db = formatLoudness(v.db);
  switch (v.kind) {
    case "onTarget":
      return t.loudness.onTarget;
    case "louder":
      return t.loudness.louder(db);
    case "quieter":
      return t.loudness.quieter(db);
    case "silent":
      return t.loudness.silent;
  }
}

/** Whether applying the suggested master raises it by more than `HARD_LIMITING_DB`. */
export function hardLimiting(measurement: Measurement, masterVolume: number): boolean {
  const suggested = measurement.suggestedMasterVolume;
  if (suggested === null || !(suggested > 0)) return false;
  if (!(masterVolume > 0)) return true;
  return 20 * Math.log10(suggested / masterVolume) > HARD_LIMITING_DB;
}

/** The export result's line: "Loudness: −13.8 LUFS · true peak −1.0 dBTP". */
export function exportLoudnessText(measurement: Measurement): string {
  return t.export.loudness(formatLoudness(measurement.integrated), formatLoudness(measurement.truePeak));
}

// ── Store ─────────────────────────────────────────────────────────────────────────────────────

export type LoudnessJob = {
  id: JobId;
  /** 0..=1, `null` until the first `job-progress`. */
  progress: number | null;
};

export type LoudnessState = {
  /** The last live reading (a `null` in `audio-levels` keeps it); `null` before any audio. */
  live: LiveReading | null;
  /** The running whole-timeline measurement. */
  job: LoudnessJob | null;
  /** The last measurement and the project it was made in. */
  result: { project: ProjectId; measurement: Measurement } | null;
  /** The last measurement failed (not cancelled). */
  failed: boolean;
};

const INITIAL: LoudnessState = { live: null, job: null, result: null, failed: false };

export const useLoudnessStore = create<LoudnessState>()(() => INITIAL);

/** Takes one `audio-levels`: a new reading replaces the last, `null` keeps it. */
export function applyLevels(levels: Pick<AudioLevels, "loudness">): void {
  if (levels.loudness == null) return;
  useLoudnessStore.setState({ live: toLiveReading(levels.loudness) });
}

/** `loudnessReport`s by job, kept until the job's `jobFinished` is handled. */
const reports = new Map<JobId, LoudnessMeasurement>();

/** The report arrives just before its job's `jobFinished`. */
export function rememberLoudnessReport(report: LoudnessReport): void {
  reports.set(report.jobId, report.measurement);
}

/** Progress of the running measurement (other jobs are ignored). */
export function loudnessProgress(event: JobProgress_Deserialize): void {
  const { job } = useLoudnessStore.getState();
  if (job?.id !== event.jobId) return;
  useLoudnessStore.setState({ job: { ...job, progress: event.progress ?? null } });
}

/** The end of a measurement: its report becomes the result; a newer one supersedes it. */
export function finishLoudness(id: JobId, project: ProjectId, error: IpcError | null): void {
  const report = reports.get(id);
  reports.delete(id);
  if (useLoudnessStore.getState().job?.id !== id) return;
  if (error) {
    if (error.kind !== "cancelled") logError(error);
    useLoudnessStore.setState({ job: null, failed: error.kind !== "cancelled" });
    return;
  }
  useLoudnessStore.setState({
    job: null,
    failed: report === undefined,
    result: report ? { project, measurement: toMeasurement(report) } : useLoudnessStore.getState().result,
  });
}

/** Measure loudness: starts the whole-timeline measurement and follows it to its end. */
export async function measureLoudness(): Promise<void> {
  const project = useProjectStore.getState().state?.project.id;
  if (project === undefined) return;
  let id: JobId;
  try {
    id = await commands.measureLoudness();
  } catch (error) {
    logError(error);
    useLoudnessStore.setState({ failed: true });
    return;
  }
  useLoudnessStore.setState({ job: { id, progress: null }, failed: false });
  void waitForJob(id).then(({ error }) => finishLoudness(id, project, error));
}

/**
 * Feeds the loudness events into this store: `audio-levels`, progress and report of the
 * measurement. A different project drops the live reading. Returns a cleanup function.
 */
export function startLoudnessSync(): () => void {
  const subscriptions = [
    events.audioLevels.listen((e) => applyLevels(e.payload)),
    events.jobProgress.listen((e) => loudnessProgress(e.payload)),
    events.loudnessReport.listen((e) => rememberLoudnessReport(e.payload)),
  ];
  for (const subscription of subscriptions) {
    subscription.catch(useAppStore.getState().reportError);
  }
  const stopProject = useProjectStore.subscribe((s, previous) => {
    if (s.state?.project.id !== previous.state?.project.id)
      useLoudnessStore.setState({ live: null, failed: false });
  });
  return () => {
    stopProject();
    for (const subscription of subscriptions) {
      void subscription.then((stop) => stop()).catch(() => undefined);
    }
  };
}
