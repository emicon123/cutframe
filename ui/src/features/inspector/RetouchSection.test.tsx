import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type ClipView_Serialize, type CutoutState, mockCommands } from "@/bindings";
import { maskTarget } from "@/features/preview/overlaySync";
import { applyRetouchToAll, findFacesFor } from "@/features/retouch/retouchActions";
import { applyFaceStates, faceProgress, MAKEUP_PRESETS, useFaceStore } from "@/features/retouch/retouchStore";
import { t } from "@/i18n";
import { pl } from "@/i18n/pl";
import { setPlayhead } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { useUiStore } from "@/stores/uiStore";

import { RetouchSection } from "./RetouchSection";
import { SECTIONS } from "./registry";
import { inspectorItems, visibleSections } from "./sections";
import { clip, projectState, S, track, visual } from "./testProject";

const tr = t.inspector.retouch;
let calls: [string, unknown][];
const names = () => calls.map(([name]) => name);
const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));

const on = (
  id: string,
  params: Record<string, string | number> = {},
): ClipView_Serialize["effects"][number] => ({
  id: `fx-${id}`,
  effect: { id, version: 1 },
  enabled: true,
  mix: { value: 1 },
  params: Object.fromEntries(Object.entries(params).map(([k, value]) => [k, { value }])),
  lut: null,
  region: null,
  missing: false,
});

function show(clips: Partial<ClipView_Serialize>[], state?: CutoutState, locked = false) {
  const views = clips.map((overrides, i) =>
    clip(`c${i}`, { start: i * 2 * S, visual: visual(), ...overrides }),
  );
  const next = projectState([track("main", "video", views, locked)]);
  useProjectStore.setState({ state: next });
  const ids = views.map(({ id }) => id);
  if (state) applyFaceStates({ revision: 1, clips: [], faces: ids.map((id) => ({ clip: id, state })) });
  render(<RetouchSection targets={inspectorItems(next.project, ids)} project={next.project} />);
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
    startFaceAnalysis: record("find", "job-1"),
    cancelJob: record("cancel"),
    addEffect: record("addEffect"),
    setEffectEnabled: record("setEffectEnabled"),
    setEffectParam: record("setEffectParam"),
    resetEffect: record("resetEffect"),
    applyEffectToAll: record("applyEffectToAll"),
    cancelGesture: () => null,
  });
  setPlayhead(S);
});

afterEach(() => {
  useFaceStore.setState(useFaceStore.getInitialState(), true);
  useProjectStore.setState({ state: null });
  setPlayhead(0);
  vi.unstubAllGlobals();
});

describe("RetouchSection (F4.07, F4.08)", () => {
  it("shows for clips with a picture from a file", () => {
    const shown = (overrides: Partial<ClipView_Serialize>) => {
      const { project } = projectState([
        track("t", "video", [clip("c", { visual: visual(), ...overrides })]),
      ]);
      return visibleSections(SECTIONS, inspectorItems(project, ["c"])).some(
        (s) => s.section.id === "retouch",
      );
    };
    expect(shown({})).toBe(true);
    expect(shown({ source: { kind: "color", color: "#000000ff" } })).toBe(false);
  });

  it("turns an effect on, then finds the faces; the body needs none", async () => {
    show([{}]);
    expect(screen.queryByTestId("retouch-skin-smooth-amount")).toBeNull();
    fireEvent.click(screen.getByTestId("retouch-skin-smooth"));
    await settle();
    expect(calls).toEqual([
      ["addEffect", { clips: ["c0"], effect: "skin-smooth", settings: null, index: null }],
      ["find", { clips: ["c0"] }],
    ]);
    calls = [];
    fireEvent.click(screen.getByTestId("retouch-body-reshape"));
    await settle();
    expect(names()).toEqual(["addEffect"]);
  });

  it("switches off without losing the settings and does not look twice for the same faces", async () => {
    show([{ effects: [on("teeth-whiten"), { ...on("eye-brighten"), enabled: false }] }], {
      kind: "ready",
      gaps: false,
    });
    fireEvent.click(screen.getByTestId("retouch-teeth-whiten"));
    await settle();
    fireEvent.click(screen.getByTestId("retouch-eye-brighten"));
    await settle();
    expect(calls).toEqual([
      ["setEffectEnabled", { refs: [{ clip: "c0", effect: "fx-teeth-whiten" }], enabled: false }],
      ["setEffectEnabled", { refs: [{ clip: "c0", effect: "fx-eye-brighten" }], enabled: true }],
    ]);
  });

  it("puts a makeup preset on in one step and marks it", async () => {
    show([{ effects: [on("makeup", MAKEUP_PRESETS.classic)] }], { kind: "ready", gaps: false });
    const preset = (id: string) => screen.getByTestId(`retouch-makeup-preset-${id}`);
    expect(preset("classic").getAttribute("aria-pressed")).toBe("true");
    expect(preset("natural").getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(preset("evening"));
    await settle();
    expect(calls).toEqual([
      [
        "addEffect",
        { clips: ["c0"], effect: "makeup", settings: { params: MAKEUP_PRESETS.evening }, index: null },
      ],
    ]);
  });

  it("offers reset and Apply to all, the latter for one clip only", async () => {
    show([{ effects: [on("face-reshape")] }, { effects: [on("face-reshape")] }]);
    expect(screen.queryByTestId("retouch-face-reshape-all")).toBeNull();
    fireEvent.click(screen.getByTestId("retouch-face-reshape-reset"));
    await act(() => applyRetouchToAll("c0", "face-reshape"));
    expect(names()).toEqual(["resetEffect", "applyEffectToAll", "find"]);
    expect(calls[2]?.[1]).toEqual({ clips: [] });
  });

  it("shows the search with its progress, and cancels it", async () => {
    show([{ effects: [on("makeup")] }], { kind: "missing", outdated: false });
    expect(screen.getByText(tr.missing)).toBeTruthy();
    fireEvent.click(screen.getByTestId("retouch-find"));
    await settle();
    act(() => {
      applyFaceStates({ revision: 2, clips: [], faces: [{ clip: "c0", state: { kind: "preparing" } }] });
      faceProgress({ jobId: "job-1", stage: "detectingFaces", progress: 0.4 } as never);
    });
    expect(screen.getByTestId("retouch-progress")).toBeTruthy();
    expect(useFaceStore.getState().job?.progress).toBe(0.4);
    // A second one does not start meanwhile.
    await act(() => findFacesFor(["c0"]));
    fireEvent.click(screen.getByRole("button", { name: /cancel/i }));
    await settle();
    expect(names()).toEqual(["find", "cancel"]);
    expect(useFaceStore.getState().job?.cancelling).toBe(true);
    // An older report changes nothing.
    act(() => applyFaceStates({ revision: 1, clips: [], faces: [] }));
    expect(useFaceStore.getState().states.size).toBe(1);
  });

  it("comes into view when the AI menu asks for it", () => {
    const scrolled = vi.fn();
    Element.prototype.scrollIntoView = scrolled;
    useUiStore.setState({ retouchRequested: true });
    show([{}]);
    expect(scrolled).toHaveBeenCalledOnce();
    expect(useUiStore.getState().retouchRequested).toBe(false);
  });

  it("is disabled on a locked track", () => {
    show([{ effects: [on("makeup")] }], undefined, true);
    expect(
      screen.getByTestId("retouch-makeup").matches(":disabled, [aria-disabled=true], [data-disabled]"),
    ).toBe(true);
    expect(screen.getByTestId("retouch-makeup-preset-fresh").matches(":disabled")).toBe(true);
  });
});

it("the box around the body has the handles of a mask, unless the clip has a mask", () => {
  const target = (...effects: ClipView_Serialize["effects"]) => {
    const { project } = projectState([track("t", "video", [clip("c", { visual: visual(), effects })])]);
    return maskTarget(project.tracks, ["c"])?.instance;
  };
  expect(target(on("body-reshape"))).toBe("fx-body-reshape");
  expect(target(on("body-reshape"), on("mask"))).toBe("fx-mask");
  expect(target({ ...on("body-reshape"), enabled: false })).toBeUndefined();
});

it("Polish names the clip whose faces are missing", () => {
  expect(pl.export.issues.facesNotReady("Plaża")).toBe("W klipie „Plaża” nie znaleziono jeszcze twarzy");
  expect(pl.export.issues.facesNotReady(null)).toContain("klipu złożonego");
});
