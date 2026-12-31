import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  type ClipView_Serialize,
  type CutoutState,
  type CutoutSubject_Serialize,
  mockCommands,
  type TrackedRegionView_Serialize,
} from "@/bindings";
import { applyCutoutStates, cutoutProgress, useCutoutStore } from "@/features/cutout/cutoutStore";
import { useTrackingStore } from "@/features/tracking/objectTracking";
import { t } from "@/i18n";
import { pl } from "@/i18n/pl";
import { setPlayhead } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";

import { CutoutSection } from "./CutoutSection";
import { inspectorItems, visibleSections } from "./sections";
import { SECTIONS } from "./registry";
import { clip, MEDIA, projectState, S, track, visual } from "./testProject";

const tc = t.inspector.cutout;
let calls: [string, unknown][];
const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));

const removal: ClipView_Serialize["effects"][number] = {
  id: "fx",
  effect: { id: "cutout", version: 1 },
  enabled: true,
  mix: { value: 1 },
  params: {},
  lut: null,
  region: null,
  missing: false,
};
const region = (id: string, number: number, media = "v"): TrackedRegionView_Serialize => ({
  id,
  media,
  kind: "object",
  number,
  name: null,
  start: 0,
  end: 2 * S,
});
const object = (marks = 0): CutoutSubject_Serialize => ({
  kind: "object",
  region: "r1",
  marks: Array.from({ length: marks }, () => ({ at: { x: 0.5, y: 0.5 }, keep: true })),
});

function show(
  clips: Partial<ClipView_Serialize>[],
  {
    locked = false,
    offline = false,
    state,
  }: { locked?: boolean; offline?: boolean; state?: CutoutState } = {},
) {
  const views = clips.map((overrides, i) =>
    clip(`c${i}`, { start: i * 2 * S, visual: visual(), trackedRegions: ["r1"], ...overrides }),
  );
  const next = projectState([track("main", "video", views, locked)]);
  next.project.trackedRegions = [region("r1", 1), region("r2", 2), region("r3", 3, "other")];
  if (offline) next.project.media = MEDIA.map((m) => ({ ...m, status: "offline" as const }));
  useProjectStore.setState({ state: next });
  if (state)
    applyCutoutStates({ revision: 1, faces: [], clips: views.map(({ id }) => ({ clip: id, state })) });
  const targets = inspectorItems(
    next.project,
    views.map(({ id }) => id),
  );
  return render(<CutoutSection targets={targets} project={next.project} />);
}

beforeEach(() => {
  calls = [];
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  const record =
    (name: string, result: unknown = null) =>
    (args: unknown) => (calls.push([name, args]), result as never);
  mockCommands({
    listCutoutModels: () => [],
    startCutout: record("start", "job-1"),
    cancelJob: record("cancel"),
    addEffect: record("addEffect"),
    setEffectParam: record("setEffectParam"),
    setCutoutSubject: record("setCutoutSubject"),
    clearCutoutMarks: record("clearCutoutMarks"),
    cancelGesture: () => null,
  });
  setPlayhead(S);
});

afterEach(() => {
  useCutoutStore.setState(useCutoutStore.getInitialState(), true);
  useTrackingStore.setState(useTrackingStore.getInitialState(), true);
  useProjectStore.setState({ state: null });
  setPlayhead(0);
  vi.unstubAllGlobals();
});

describe("CutoutSection (F4.01, F4.02)", () => {
  it("shows for video, photos and freeze frames, not for sound, colours and looping stickers", () => {
    const shown = (overrides: Partial<ClipView_Serialize>) => {
      const { project } = projectState([
        track("t", "video", [clip("c", { visual: visual(), ...overrides })]),
      ]);
      return visibleSections(SECTIONS, inspectorItems(project, ["c"])).some((s) => s.section.id === "cutout");
    };
    const source = { kind: "media", media: "v", sourceIn: 0, speed: 100, reverse: false } as const;
    expect(shown({})).toBe(true);
    expect(shown({ source: { ...source, media: "img" } })).toBe(true);
    expect(shown({ source: { kind: "freeze", media: "v", sourceTime: 0 } })).toBe(true);
    expect(shown({ source: { ...source, loopLen: S } })).toBe(false);
    expect(shown({ source: { kind: "color", color: "#000000ff" } })).toBe(false);
    expect(shown({ visual: null })).toBe(false);
  });

  it("is one switch until it is on", async () => {
    show([{}]);
    expect(screen.queryByTestId("cutout-subject")).toBeNull();
    fireEvent.click(screen.getByTestId("cutout-enable"));
    await settle();
    expect(calls.map(([name]) => name)).toEqual(["addEffect", "start"]);
  });

  it("offers people and the clip's own objects, and changes the subject in one step", async () => {
    show([{ effects: [removal] }], { state: { kind: "ready", gaps: false } });
    const select = screen.getByTestId<HTMLSelectElement>("cutout-subject");
    expect([...select.options].map((option) => option.text)).toEqual([tc.people, "Object 1"]);
    expect(select.value).toBe("people");
    expect(screen.queryByTestId("cutout-keep")).toBeNull();
    fireEvent.change(select, { target: { value: "r1" } });
    await settle();
    expect(calls).toEqual([
      [
        "setCutoutSubject",
        { clip: "c0", subject: { kind: "object", region: "r1" }, removeBackground: false },
      ],
      ["start", { clips: ["c0"], allowDownload: false }],
    ]);
  });

  it("arms Track object from here", () => {
    show([{ effects: [removal], trackedRegions: [] }]);
    expect(screen.getByRole("option", { name: tc.noObjects })).toBeDisabled();
    fireEvent.click(screen.getByTestId("cutout-track"));
    expect(useTrackingStore.getState().drawing).toEqual({ clip: "c0" });
    fireEvent.click(screen.getByTestId("cutout-track"));
    expect(useTrackingStore.getState().drawing).toBeNull();
  });

  it("offers any object of the video on a freeze frame, and only people on a photo", () => {
    const freeze = show([
      { effects: [removal], trackedRegions: [], source: { kind: "freeze", media: "v", sourceTime: 0 } },
    ]);
    const select = screen.getByTestId<HTMLSelectElement>("cutout-subject");
    expect([...select.options].map((option) => option.value)).toEqual(["people", "r1", "r2"]);
    expect(screen.queryByTestId("cutout-track")).toBeNull();
    freeze.unmount();
    show([
      {
        effects: [removal],
        source: { kind: "media", media: "img", sourceIn: 0, speed: 100, reverse: false },
      },
    ]);
    expect(screen.queryByTestId("cutout-subject")).toBeNull();
    expect(screen.getByTestId("cutout-photo-hint").textContent).toBe(tc.photo);
  });

  it("says what a missing cutout means and how long it takes, and prepares it", async () => {
    show([{ effects: [removal] }], { state: { kind: "missing", outdated: false } });
    expect(screen.getByTestId("cutout-state").textContent).toBe(tc.missing);
    expect(screen.getByText(tc.takes.people)).toBeTruthy();
    const button = screen.getByTestId("cutout-prepare");
    expect(button.textContent).toBe(tc.prepare);
    fireEvent.click(button);
    await settle();
    expect(calls).toEqual([["start", { clips: ["c0"], allowDownload: false }]]);
  });

  it("asks for an update after a change, and waits for another clip's job", () => {
    show([{ effects: [removal], visual: visual({ cutout: object(2) }) }], {
      state: { kind: "missing", outdated: true },
    });
    expect(screen.getByTestId("cutout-prepare").textContent).toBe(tc.update);
    expect(screen.getByText(tc.takes.object)).toBeTruthy();
    act(() =>
      useCutoutStore.setState({ job: { id: "x", stage: "cuttingOut", progress: null, cancelling: false } }),
    );
    expect(screen.getByTestId("cutout-prepare")).toBeDisabled();
    expect(screen.getByText(tc.busy)).toBeTruthy();
  });

  it("shows the download, then the progress, with Cancel", async () => {
    useCutoutStore.setState({
      job: { id: "job-1", stage: "downloadingModel", progress: null, cancelling: false },
    });
    show([{ effects: [removal] }], { state: { kind: "preparing" } });
    expect(screen.getByText(t.mediaBin.job.stages.downloadingModel)).toBeTruthy();
    act(() => cutoutProgress({ jobId: "job-1", stage: "cuttingOut", progress: 0.4 }));
    expect(screen.getByText(tc.running)).toBeTruthy();
    expect(screen.getByTestId("cutout-progress").getAttribute("aria-valuenow")).toBe("40");
    fireEvent.click(screen.getByTestId("cutout-progress-cancel"));
    await settle();
    expect(calls).toEqual([["cancel", { id: "job-1" }]]);
  });

  it.each([
    [{ kind: "ready", gaps: false }, tc.ready],
    [{ kind: "ready", gaps: true }, tc.gaps],
    [{ kind: "unavailable" }, tc.offline],
  ] satisfies [CutoutState, string][])("words the state %j", (state, text) => {
    show([{ effects: [removal] }], { state });
    expect(screen.getByTestId("cutout-state").textContent).toBe(text);
    expect(screen.queryByTestId("cutout-prepare")).toBeNull();
  });

  it("shows subject and state without the switch while another effect needs the cutout", () => {
    show([{}], { state: { kind: "missing", outdated: false } });
    expect(screen.getByTestId<HTMLInputElement>("cutout-enable").checked).toBe(false);
    expect(screen.getByTestId("cutout-subject")).toBeTruthy();
    expect(screen.getByTestId("cutout-prepare")).toBeTruthy();
    expect(screen.queryByTestId("cutout-shift")).toBeNull();
  });

  it("turns the brushes on and off and clears the marks", async () => {
    show([{ effects: [removal], visual: visual({ cutout: object(2) }) }], {
      state: { kind: "ready", gaps: false },
    });
    const keep = screen.getByTestId("cutout-keep");
    fireEvent.click(keep);
    expect(useCutoutStore.getState().brush).toEqual({ clip: "c0", keep: true });
    expect(keep.getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("cutout-brush-hint").textContent).toBe(tc.brushHint);
    fireEvent.click(screen.getByTestId("cutout-remove"));
    expect(useCutoutStore.getState().brush).toEqual({ clip: "c0", keep: false });
    fireEvent.click(screen.getByTestId("cutout-remove"));
    expect(useCutoutStore.getState().brush).toBeNull();
    fireEvent.click(screen.getByTestId("cutout-clear-marks"));
    await settle();
    expect(calls).toEqual([["clearCutoutMarks", { clip: "c0" }]]);
  });

  it("has no brush off the clip, and nothing to clear without marks", () => {
    show([{ effects: [removal], visual: visual({ cutout: object() }) }]);
    expect(screen.getByTestId("cutout-keep")).toBeEnabled();
    expect(screen.getByTestId("cutout-clear-marks")).toBeDisabled();
    act(() => setPlayhead(9 * S));
    expect(screen.getByTestId("cutout-keep")).toBeDisabled();
  });

  it("edits several clips with one switch, without a subject", () => {
    show([{ effects: [removal] }, { effects: [removal] }], { state: { kind: "missing", outdated: false } });
    expect(screen.getByText(tc.oneClip)).toBeTruthy();
    expect(screen.queryByTestId("cutout-subject")).toBeNull();
    fireEvent.click(screen.getByTestId("cutout-invert"));
    expect(screen.getByTestId("cutout-shift")).toBeTruthy();
  });

  it("shows a mixed switch when only some clips have it", () => {
    show([{ effects: [removal] }, {}]);
    expect(screen.getByTestId<HTMLInputElement>("cutout-enable").indeterminate).toBe(true);
    expect(screen.queryByTestId("cutout-shift")).toBeNull();
  });

  it("is read only on a locked track", () => {
    show([{ effects: [removal], visual: visual({ cutout: object(1) }) }], { locked: true });
    for (const id of [
      "cutout-enable",
      "cutout-subject",
      "cutout-invert",
      "cutout-keep",
      "cutout-clear-marks",
    ])
      expect(screen.getByTestId(id)).toBeDisabled();
  });
});

it("quotes the clip in Polish and says so when it is inside a compound clip", () => {
  expect(pl.export.issues.cutoutNotReady("Plaża")).toBe("Wycięcie klipu „Plaża” nie jest gotowe");
  expect(pl.export.issues.cutoutNotReady(null)).toContain("klipu złożonego");
});
