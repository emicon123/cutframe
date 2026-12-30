/**
 * The *Highlights* view of the *Auto* tab (F4.12; design `auto-highlights-edit.md` §8): the analysed
 * clip, the settings (kept for the session), the fragments Rust chose with them, the ones the user
 * unchecked and the clips made of them. Rust holds the analysis and says when it no longer fits.
 */
import { create } from "zustand";

import {
  type ClipId,
  commands,
  type Highlight_Serialize,
  type HighlightList_Serialize,
  type HighlightsAddedReport,
  type JobId,
  type JobProgress_Deserialize,
  type Time,
  type TimeRange,
} from "@/bindings";
import { t } from "@/i18n";
import { isIpcError, logError } from "@/ipc/errors";
import { coalesced } from "@/ipc/projectQuery";
import { secondsToFlicks } from "@/lib/time";

import { type AutoJob, autoJobProgress, cancelAutoJob, type JobSlot, runAutoJob } from "./autoJob";

/** *Up to*, in seconds. */
export const LENGTHS = [15, 30, 60] as const;
export const MAX_COUNT = 10;

/** A clip made of a fragment. `centred`: nobody was found in it to keep in view. */
export type AddedClip = { clip: ClipId; centred: boolean };

type HighlightState = {
  /** The clip the view is about: the analysed one, or one picked in the clip menu. */
  clip: ClipId | null;
  /** The last finished analysis; a new object for every run. */
  analysis: { clip: ClipId } | null;
  job: AutoJob | null;
  /** Adding the checked fragments; only the 9:16 kind takes long enough to be seen. */
  adding: AutoJob | null;
  /** From the click on *Add* to the end of its job, so that a second click adds nothing. */
  addingBusy: boolean;
  maxLength: Time;
  count: number;
  vertical: boolean;
  /** `null` until the first answer. */
  list: HighlightList_Serialize | null;
  /** `rangeKey`s of the fragments the user unchecked. */
  unchecked: ReadonlySet<string>;
  /** By `rangeKey`. A clip may be gone again (undo, delete): look it up in the project. */
  added: ReadonlyMap<string, AddedClip>;
  /** The clip or its media changed since the analysis. */
  stale: boolean;
};

const NO_RESULT = {
  analysis: null,
  list: null,
  unchecked: new Set<string>(),
  added: new Map<string, AddedClip>(),
  stale: false,
} as const;

export const useHighlightStore = create<HighlightState>()(() => ({
  ...NO_RESULT,
  clip: null,
  job: null,
  adding: null,
  addingBusy: false,
  maxLength: secondsToFlicks(30),
  count: 5,
  vertical: false,
}));

export const rangeKey = (range: TimeRange): string => `${range.start}:${range.end}`;

const analysisSlot: JobSlot = {
  get: () => useHighlightStore.getState().job,
  set: (job) => useHighlightStore.setState({ job }),
};
const addingSlot: JobSlot = {
  get: () => useHighlightStore.getState().adding,
  set: (adding) => useHighlightStore.setState({ adding }),
};

// ── Choosing ──────────────────────────────────────────────────────────────────────────────────

const search = coalesced(async () => {
  const { analysis, maxLength, count } = useHighlightStore.getState();
  if (!analysis) return;
  // An answer for an analysis that was replaced or dropped meanwhile is ignored.
  const current = () => useHighlightStore.getState().analysis === analysis;
  try {
    const list = await commands.findHighlights({ maxLength, count });
    if (current()) useHighlightStore.setState({ list, stale: false });
  } catch (error) {
    if (!current()) return;
    if (isIpcError(error) && error.kind === "stale") useHighlightStore.setState({ stale: true });
    else logError(error);
  }
});

/** Asks for the fragments again (once per frame): new settings, or the project changed. */
export const findAgain = (): void => search.trigger();

export function changeHighlightSettings(settings: Partial<Pick<HighlightState, "maxLength" | "count">>) {
  useHighlightStore.setState(settings);
  findAgain();
}

export function setVertical(vertical: boolean): void {
  useHighlightStore.setState({ vertical });
}

export function setHighlightChecked(range: TimeRange, checked: boolean): void {
  useHighlightStore.setState(({ unchecked }) => {
    const next = new Set(unchecked);
    if (checked) next.delete(rangeKey(range));
    else next.add(rangeKey(range));
    return { unchecked: next };
  });
}

// ── Jobs ──────────────────────────────────────────────────────────────────────────────────────

/** `highlightsAddedReport`s by job, kept until the job's `jobFinished` is handled. */
const reports = new Map<JobId, HighlightsAddedReport>();

/** Fed by `autoSync`: the report arrives just before the job's `jobFinished`. */
export function rememberHighlightsAdded(report: HighlightsAddedReport): void {
  reports.set(report.jobId, report);
}

export function highlightProgress(event: JobProgress_Deserialize): void {
  autoJobProgress(analysisSlot, event);
  autoJobProgress(addingSlot, event);
}

export const cancelHighlightAnalysis = (): void => cancelAutoJob(analysisSlot);
export const cancelAddingHighlights = (): void => cancelAutoJob(addingSlot);

/** Another project was opened. The settings stay. */
export function forgetHighlights(): void {
  useHighlightStore.setState({ ...NO_RESULT, clip: null });
}

/** The clip menu: shows the view for `clip`, without starting anything. */
export function chooseHighlightClip(clip: ClipId): void {
  useHighlightStore.setState({ clip });
}

export async function startHighlightAnalysis(clip: ClipId): Promise<void> {
  if (useHighlightStore.getState().job) return;
  useHighlightStore.setState({ clip });
  const end = await runAutoJob(
    analysisSlot,
    () => commands.startHighlightAnalysis(clip),
    t.auto.highlights.failed,
  );
  if (!end.ok) return;
  useHighlightStore.setState({ ...NO_RESULT, analysis: { clip } });
  findAgain();
}

/** Copies `highlights` to the end of the main track, in one undo step (`addHighlights`). */
export async function addHighlights(highlights: readonly Highlight_Serialize[]): Promise<void> {
  const { analysis, vertical, addingBusy } = useHighlightStore.getState();
  if (!analysis || addingBusy || highlights.length === 0) return;
  const ranges = highlights.map((highlight) => highlight.range);
  useHighlightStore.setState({ addingBusy: true });
  const end = await runAutoJob(
    addingSlot,
    () =>
      commands.startAddingHighlights({
        clip: analysis.clip,
        ranges,
        name: t.auto.highlights.clipName,
        vertical,
      }),
    t.auto.highlights.addFailed,
  );
  useHighlightStore.setState({ addingBusy: false });
  // Replaced by another analysis or project meanwhile: its rows are gone.
  if (useHighlightStore.getState().analysis !== analysis) return;
  if (!end.ok) {
    if (end.stale) useHighlightStore.setState({ stale: true });
    return;
  }
  const report = reports.get(end.id);
  reports.delete(end.id);
  if (!report) return;
  useHighlightStore.setState(({ added }) => {
    const next = new Map(added);
    ranges.forEach((range, index) => {
      const clip = report.clips[index];
      if (clip !== undefined)
        next.set(rangeKey(range), { clip, centred: report.withoutSubject.includes(clip) });
    });
    return { added: next };
  });
}
