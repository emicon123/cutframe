import { mockConvertFileSrc } from "@tauri-apps/api/mocks";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { mockCommands, type TrackedRegionView_Serialize } from "@/bindings";
import { useFaceBlurStore } from "@/features/effects/faceBlur";
import { useLibraryStore } from "@/features/library/libraryStore";
import { facesTarget, useFaceChoiceStore } from "@/features/tracking/faceChoice";
import { t } from "@/i18n";
import { useProjectStore } from "@/stores/projectStore";
import { clearSelection, setSelection } from "@/stores/selectionStore";

import { Inspector } from "./Inspector";
import { clip, projectState, track, visual } from "./testProject";

const tf = t.inspector.faceBlur;
let calls: [string, unknown][];

const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));
const sent = (name: string) => calls.filter(([command]) => command === name).map(([, args]) => args);

function show(selected = "video", locked = false) {
  useProjectStore.setState({
    state: projectState([
      track(
        "main",
        "video",
        [
          clip("video", { visual: visual() }),
          clip("other", { start: 2 * 705_600_000, visual: visual() }),
          clip("card", {
            start: 4 * 705_600_000,
            visual: visual(),
            source: { kind: "color", color: "#ff0000ff" },
          }),
        ],
        locked,
      ),
    ]),
  });
  act(() => setSelection([selected]));
  render(<Inspector />);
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
  useLibraryStore.setState({ effects: [], status: "ready" });
  mockConvertFileSrc("windows");
  mockCommands({
    startFaceBlur: (args) => (calls.push(["startFaceBlur", args]), "job-1"),
    startFindFaces: (args) => (calls.push(["startFindFaces", args]), "job-2"),
    blurTrackedRegions: (args) => (calls.push(["blurTrackedRegions", args]), ["fx"]),
    cancelJob: (args) => (calls.push(["cancelJob", args]), null),
    evaluateClip: () => ({ visual: null, volume: null, effects: [] }),
    cancelGesture: () => null,
  });
});

afterEach(() => {
  act(() => clearSelection());
  useFaceBlurStore.setState({ job: null, mode: "blur", strength: null });
  useFaceChoiceStore.setState({ listed: null, boxes: true, chosen: new Set() });
  useProjectStore.setState({ state: null });
  vi.unstubAllGlobals();
});

describe("Blur faces row (F3.39)", () => {
  it("starts the analysis with the chosen mode", async () => {
    show();
    expect(screen.getByTestId("face-blur-strength")).toBeTruthy();
    expect(screen.getByText(tf.hint)).toBeTruthy();
    fireEvent.click(screen.getByTestId("face-blur-mode-mosaic"));
    fireEvent.click(screen.getByTestId("face-blur-button"));
    await settle();
    expect(sent("startFaceBlur")).toEqual([{ request: { clip: "video", mode: "mosaic", strength: 0.04 } }]);
    // Running for this clip: progress and Cancel instead of the button.
    expect(screen.queryByTestId("face-blur-button")).toBeNull();
    act(() => useFaceBlurStore.setState((s) => ({ job: s.job && { ...s.job, progress: 0.42 } })));
    expect(screen.getByTestId("face-blur-progress").getAttribute("aria-valuenow")).toBe("42");
    fireEvent.click(screen.getByTestId("face-blur-cancel"));
    await settle();
    expect(sent("cancelJob")).toEqual([{ id: "job-1" }]);
    expect(screen.getByTestId<HTMLButtonElement>("face-blur-cancel").disabled).toBe(true);
  });

  it("shows the progress only on the analysed clip; others wait", () => {
    useFaceBlurStore.setState({
      job: { id: "job-1", action: "blur", clip: "video", progress: 0.5, cancelling: false },
    });
    show("other");
    expect(screen.queryByTestId("face-blur-progress")).toBeNull();
    expect(screen.getByTestId<HTMLButtonElement>("face-blur-button").disabled).toBe(true);
    expect(screen.getByText(tf.running)).toBeTruthy();
  });

  it("is disabled on a locked track and absent for clips without media", () => {
    show("video", true);
    expect(screen.getByTestId<HTMLButtonElement>("face-blur-button").disabled).toBe(true);
    act(() => setSelection(["card"]));
    expect(screen.queryByTestId("face-blur-row")).toBeNull();
  });
});

describe("Face list (task 0775)", () => {
  const face = (n: number): TrackedRegionView_Serialize => ({
    id: `f${n}`,
    media: "v",
    kind: n === 0 ? "object" : "face",
    number: n,
    name: n === 2 ? "Anna" : null,
    start: 0,
    end: 1,
  });

  /** A clip with one tracked object and `count` faces, the first of them blurred. */
  function showFaces(count: number) {
    const regions = Array.from({ length: count + 1 }, (_, n) => face(n));
    const state = projectState([
      track("main", "video", [
        clip("video", {
          visual: visual(),
          trackedRegions: regions.map((r) => r.id),
          effects: [
            {
              id: "fx",
              effect: { id: "privacy-blur", version: 1 },
              enabled: true,
              mix: { value: 1 },
              params: {},
              lut: null,
              region: "f1",
              missing: false,
            },
          ],
        }),
      ]),
    ]);
    state.project.trackedRegions = regions;
    useProjectStore.setState({ state });
    act(() => setSelection(["video"]));
    return render(<Inspector />);
  }
  const boxes = () => {
    const project = useProjectStore.getState().state?.project;
    return facesTarget(useFaceChoiceStore.getState(), project?.tracks ?? [], project?.trackedRegions ?? [], [
      "video",
    ]);
  };

  it("finds the faces of the clip", async () => {
    show();
    expect(screen.queryByTestId("face-list")).toBeNull();
    fireEvent.click(screen.getByTestId("find-faces-button"));
    await settle();
    expect(sent("startFindFaces")).toEqual([{ clip: "video" }]);
  });

  it("lists faces only, none ticked, and blurs just the ticked ones", async () => {
    showFaces(3);
    const list = within(screen.getByTestId("face-list"));
    expect(list.getAllByTestId("tracked-object-name").map((e) => e.textContent)).toEqual([
      t.inspector.tracking.defaultNames.face(1),
      "Anna",
      t.inspector.tracking.defaultNames.face(3),
    ]);
    expect(within(screen.getByTestId("face-row-f1")).getByTestId("face-row-blurred")).toBeTruthy();
    expect(screen.getAllByTestId("face-row-blurred")).toHaveLength(1);
    const blur = screen.getByTestId<HTMLButtonElement>("face-list-blur");
    expect(blur.disabled).toBe(true);
    fireEvent.click(within(screen.getByTestId("face-row-f2")).getByTestId("face-row-choose"));
    expect(
      boxes()
        ?.faces.filter((f) => f.chosen)
        .map((f) => f.region),
    ).toEqual(["f2"]);
    fireEvent.click(blur);
    await settle();
    expect(sent("blurTrackedRegions")).toEqual([
      { request: { clip: "video", regions: ["f2"], mode: "blur", strength: 0.04 } },
    ]);
    expect(useFaceChoiceStore.getState().chosen.size).toBe(0);
  });

  it("refuses more than eight at once and says so", () => {
    showFaces(9);
    fireEvent.click(screen.getByTestId("face-list-all"));
    expect(screen.getByTestId<HTMLButtonElement>("face-list-blur").disabled).toBe(true);
    expect(screen.getByText(tf.tooMany(8))).toBeTruthy();
    fireEvent.click(screen.getByTestId("face-list-all"));
    expect(useFaceChoiceStore.getState().chosen.size).toBe(0);
  });

  it("draws the boxes only while the list is shown and they are on", () => {
    const { unmount } = showFaces(2);
    expect(boxes()?.faces).toHaveLength(2);
    fireEvent.click(screen.getByTestId("face-list-boxes"));
    expect(boxes()).toBeNull();
    fireEvent.click(screen.getByTestId("face-list-boxes"));
    unmount();
    expect(boxes()).toBeNull();
  });

  it("names the blur after its face in the effect list", () => {
    showFaces(1);
    expect(screen.getByText(`${t.inspector.tracking.defaultNames.face(1)} · privacy-blur`)).toBeTruthy();
  });
});
