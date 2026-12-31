import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type EffectInfo_Serialize, mockCommands, type TrackedRegionView_Serialize } from "@/bindings";
import { useCutoutStore } from "@/features/cutout/cutoutStore";
import { useFaceBlurStore } from "@/features/effects/faceBlur";
import { useLibraryStore } from "@/features/library/libraryStore";
import { useTrackingStore } from "@/features/tracking/objectTracking";
import { t } from "@/i18n";
import { setPlayhead } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { clearSelection, setSelection } from "@/stores/selectionStore";

import { Inspector } from "./Inspector";
import { clip, projectState, S, track, visual } from "./testProject";

const tt = t.inspector.tracking;
let calls: [string, unknown][];

const SPOTLIGHT = {
  id: "spotlight",
  version: 1,
  kind: "effect",
  category: "basic",
  name: { en: "Spotlight" },
  description: null,
  tags: {},
  params: [
    {
      id: "center",
      name: { en: "Centre" },
      spec: { type: "point" },
      default: { x: 0.5, y: 0.5 },
      animatable: true,
      ui: null,
      unit: null,
    },
  ],
  preview: null,
  defaultDuration: null,
  slots: [],
  looping: false,
  textOnly: false,
  matte: false,
  faces: false,
  hidden: false,
} satisfies EffectInfo_Serialize;

const region = (id: string, number: number, name: string | null = null): TrackedRegionView_Serialize => ({
  id,
  media: "v",
  kind: "object",
  number,
  name,
  start: 0,
  end: 2 * S,
});

const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));
const sent = (name: string) => calls.filter(([command]) => command === name).map(([, args]) => args);

function show(selected: string, options: { locked?: boolean; regions?: string[] } = {}) {
  const state = projectState([
    track(
      "main",
      "video",
      [
        clip("video", {
          visual: visual(),
          trackedRegions: options.regions ?? ["r1", "r2"],
          effects: [
            {
              id: "fx",
              effect: { id: "spotlight", version: 1 },
              enabled: true,
              mix: { value: 1 },
              params: {},
              lut: null,
              region: null,
              missing: false,
            },
          ],
        }),
      ],
      options.locked,
    ),
    track("titles", "text", [
      clip("title", {
        start: S / 2,
        visual: visual(),
        source: { kind: "text", content: "Hi", style: null } as never,
      }),
    ]),
  ]);
  state.project.trackedRegions = [region("r1", 1), region("r2", 2, "Ball")];
  useProjectStore.setState({ state });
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
  useLibraryStore.setState({ effects: [SPOTLIGHT], status: "ready" });
  const record =
    (name: string, result: unknown = null) =>
    (args: unknown) => (calls.push([name, args]), result as never);
  mockCommands({
    startObjectTracking: record("startObjectTracking", "job-1"),
    cancelJob: record("cancelJob"),
    listCutoutModels: () => [],
    setCutoutSubject: record("setCutoutSubject"),
    startCutout: record("startCutout", "job-2"),
    renameTrackedRegion: record("renameTrackedRegion"),
    removeTrackedRegion: record("removeTrackedRegion"),
    blurTrackedRegions: record("blurTrackedRegions", ["fx-2"]),
    followTrackedRegion: record("followTrackedRegion"),
    attachTrackedRegion: record("attachTrackedRegion"),
    evaluateClip: () => ({ visual: null, volume: null, effects: [] }),
    cancelGesture: () => null,
  });
  setPlayhead(S);
});

afterEach(() => {
  act(() => {
    clearSelection();
    setPlayhead(0);
  });
  useTrackingStore.setState({ drawing: null, draft: null, job: null, selected: null });
  useCutoutStore.setState(useCutoutStore.getInitialState(), true);
  useFaceBlurStore.setState({ job: null, mode: "blur", strength: null });
  useProjectStore.setState({ state: null });
  vi.unstubAllGlobals();
});

describe("Tracked objects section (F3.38)", () => {
  it("arms the draw mode and cancels it", () => {
    show("video");
    fireEvent.click(screen.getByTestId("track-object-button"));
    expect(useTrackingStore.getState().drawing).toEqual({ clip: "video" });
    expect(screen.getByTestId("track-object-hint").textContent).toBe(tt.drawHint);
    fireEvent.click(screen.getByTestId("track-object-cancel-draw"));
    expect(useTrackingStore.getState().drawing).toBeNull();
    expect(screen.getByTestId("track-object-button")).toBeTruthy();
  });

  it("is disabled with the playhead off the clip, on a locked track and while another job runs", () => {
    show("video");
    act(() => setPlayhead(5 * S));
    expect(screen.getByTestId<HTMLButtonElement>("track-object-button").disabled).toBe(true);
    expect(screen.getByText(tt.outside)).toBeTruthy();
    act(() => {
      setPlayhead(S);
      useTrackingStore.setState({
        job: { id: "job-9", clip: "elsewhere", progress: null, cancelling: false },
      });
    });
    expect(screen.getByText(tt.running)).toBeTruthy();
    expect(screen.queryByTestId("track-object-progress")).toBeNull();
  });

  it("shows the running job's progress and cancels it", async () => {
    useTrackingStore.setState({ job: { id: "job-1", clip: "video", progress: 0.42, cancelling: false } });
    show("video");
    expect(screen.getByTestId("track-object-progress").getAttribute("aria-valuenow")).toBe("42");
    fireEvent.click(screen.getByTestId("track-object-cancel"));
    await settle();
    expect(sent("cancelJob")).toEqual([{ id: "job-1" }]);
  });

  it("lists, selects, renames, blurs and deletes the clip's tracked objects", async () => {
    show("video");
    const rows = screen.getAllByTestId("tracked-object-name").map((row) => row.textContent);
    expect(rows).toEqual(["Object 1", "Ball"]);
    const first = within(screen.getByTestId("tracked-object-row-r1"));
    fireEvent.click(first.getByTestId("tracked-object-name"));
    expect(useTrackingStore.getState().selected).toEqual({ clip: "video", region: "r1" });

    fireEvent.doubleClick(first.getByTestId("tracked-object-name"));
    const input = screen.getByTestId<HTMLInputElement>("tracked-object-name-input");
    fireEvent.change(input, { target: { value: " Dog " } });
    fireEvent.keyDown(input, { key: "Enter" });
    fireEvent.blur(input);

    fireEvent.click(first.getByTestId("tracked-object-blur"));
    fireEvent.click(first.getByTestId("tracked-object-delete"));
    await settle();
    expect(sent("renameTrackedRegion")).toEqual([{ region: "r1", name: "Dog" }]);
    // An untouched strength slider sends the package default, never `null`.
    expect(sent("blurTrackedRegions")).toEqual([
      { request: { clip: "video", regions: ["r1"], mode: "blur", strength: 0.04 } },
    ]);
    expect(sent("removeTrackedRegion")).toEqual([{ region: "r1" }]);
  });

  it("cuts an object out, and keeps one that a cutout shows from being deleted (task 0930)", async () => {
    show("video");
    fireEvent.click(
      within(screen.getByTestId("tracked-object-row-r2")).getByTestId("tracked-object-cut-out"),
    );
    await settle();
    expect(sent("setCutoutSubject")).toEqual([
      { clip: "video", subject: { kind: "object", region: "r2" }, removeBackground: true },
    ]);
    expect(sent("startCutout")).toEqual([{ clips: ["video"], allowDownload: false }]);

    const state = structuredClone(useProjectStore.getState().state);
    const cut = state?.project.tracks[0]?.clips[0];
    if (!state || !cut) throw new Error("no clip");
    cut.visual = visual({ cutout: { kind: "object", region: "r2" } });
    act(() => useProjectStore.setState({ state }));
    const button = (id: string) =>
      within(screen.getByTestId(`tracked-object-row-${id}`)).getByTestId("tracked-object-delete");
    expect(button("r2")).toBeDisabled();
    expect(button("r2").parentElement?.title).toBe(t.inspector.cutout.regionInUse);
    expect(button("r1")).toBeEnabled();
  });

  it("shows the empty list text", () => {
    show("video", { regions: [] });
    expect(screen.getByText(tt.empty)).toBeTruthy();
  });

  it("lets an effect with a point follow one of the clip's objects", async () => {
    show("video");
    const select = screen.getByTestId<HTMLSelectElement>("effect-follow-object");
    expect([...select.options].map((option) => option.textContent)).toEqual([
      tt.followEffectPlaceholder,
      "Object 1",
      "Ball",
    ]);
    fireEvent.change(select, { target: { value: "r2" } });
    await settle();
    expect(sent("attachTrackedRegion")).toEqual([
      { request: { instance: { clip: "video", effect: "fx" }, region: "r2" } },
    ]);
  });
});

describe("Follow row (F3.38)", () => {
  it("keys another clip to an object of the video under it, at the playhead", async () => {
    show("title");
    const select = screen.getByTestId<HTMLSelectElement>("follow-object-select");
    expect([...select.options].map((option) => option.textContent)).toEqual([
      "Object 1 · video",
      "Ball · video",
    ]);
    fireEvent.change(select, { target: { value: "video|r2" } });
    fireEvent.click(screen.getByTestId("follow-object-apply"));
    await settle();
    expect(sent("followTrackedRegion")).toEqual([
      { request: { follower: "title", source: "video", region: "r2", at: S } },
    ]);
  });

  it("is absent for the tracked clip itself", () => {
    show("video");
    expect(screen.queryByTestId("follow-object-select")).toBeNull();
  });
});
