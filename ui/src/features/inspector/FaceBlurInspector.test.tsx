import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { mockCommands } from "@/bindings";
import { useFaceBlurStore } from "@/features/effects/faceBlur";
import { useLibraryStore } from "@/features/library/libraryStore";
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
  mockCommands({
    startFaceBlur: (args) => (calls.push(["startFaceBlur", args]), "job-1"),
    cancelJob: (args) => (calls.push(["cancelJob", args]), null),
    evaluateClip: () => ({ visual: null, volume: null, effects: [] }),
    cancelGesture: () => null,
  });
});

afterEach(() => {
  act(() => clearSelection());
  useFaceBlurStore.setState({ job: null, mode: "blur", strength: null });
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
    useFaceBlurStore.setState({ job: { id: "job-1", clip: "video", progress: 0.5, cancelling: false } });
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
