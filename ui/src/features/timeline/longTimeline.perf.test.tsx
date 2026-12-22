/**
 * Timings of the timeline on long projects (task 0700, F3.49). Not a gate: skipped unless
 * `TIMELINE_BENCH=1`, then it prints a table:
 * `TIMELINE_BENCH=1 pnpm --dir ui exec vitest run longTimeline.perf --reporter=verbose` (PowerShell: `$env:TIMELINE_BENCH=1`).
 */
import { act, cleanup, render } from "@testing-library/react";
import { describe, it, vi } from "vitest";

import { TooltipProvider } from "@/components/ui/tooltip";
import { clipFlags } from "@/features/editor/actions";
import { useProjectStore } from "@/stores/projectStore";
import { setSelection } from "@/stores/selectionStore";

import { hitTest } from "./hitTest";
import { trackTop } from "./geometry";
import { drawTimeline } from "./renderer";
import { longProject, sceneOf, stubContext, VIEWS } from "./testLongTimeline";
import { Timeline } from "./Timeline";
import { cutsOf, transitionHit } from "./transitions";

const row = (name: string, samples: number[]) => {
  samples.sort((a, b) => a - b);
  const at = (q: number) => (samples[Math.floor((samples.length - 1) * q)] ?? 0).toFixed(3);
  return `${name.padEnd(44)} p50 ${at(0.5).padStart(8)} ms   p95 ${at(0.95).padStart(8)} ms`;
};

function measure(name: string, run: (i: number) => unknown, times = 300): string {
  for (let i = 0; i < 100; i++) run(i);
  const samples: number[] = [];
  for (let i = 0; i < times; i++) {
    const start = performance.now();
    run(i);
    samples.push(performance.now() - start);
  }
  return row(name, samples);
}

describe.skipIf(!process.env.TIMELINE_BENCH)("long timeline timings", () => {
  it("prints the table", () => {
    const lines: string[] = [];
    for (const count of [500, 1000]) {
      const state = longProject(count);
      const { tracks } = state.project;
      const ctx = stubContext();
      for (const [name, viewport] of Object.entries(VIEWS)) {
        const scene = sceneOf(state, { viewport });
        lines.push(measure(`${count} drawTimeline ${name}`, () => drawTimeline(ctx, scene)));
      }
      const y = trackTop(2) + 40;
      const view = VIEWS.zoomedIn;
      lines.push(
        measure(
          `${count} cutsOf all tracks x100`,
          () => {
            for (let i = 0; i < 100; i++) tracks.forEach((track, index) => cutsOf(track, index));
          },
          50,
        ),
      );
      lines.push(
        measure(`${count} hitTest x100`, () => {
          for (let i = 0; i < 100; i++) hitTest(i * 15, y, tracks, view);
        }),
      );
      lines.push(
        measure(
          `${count} transitionHit x100`,
          () => {
            for (let i = 0; i < 100; i++) transitionHit(i * 15, y, tracks, view);
          },
          50,
        ),
      );
      lines.push(measure(`${count} media map + offline set`, () => sceneOf(state).media.size));
      const one = [tracks[2]?.clips[100]?.id ?? ""];
      lines.push(measure(`${count} clipFlags, 1 selected`, () => clipFlags({ ...state }, one)));
    }
    console.log(lines.join("\n"));
  }, 120_000);

  it("prints the cost of a project-changed to the mounted timeline (jsdom, development React)", () => {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation((() => stubContext()) as never);
    const lines: string[] = [];
    for (const count of [500, 1000]) {
      const state = longProject(count);
      useProjectStore.setState({ state });
      setSelection(["main-100"]);
      render(
        <TooltipProvider>
          <Timeline />
        </TooltipProvider>,
      );
      const samples: number[] = [];
      for (let revision = 2; revision < 80; revision++) {
        const next = { ...structuredClone(state), revision };
        const start = performance.now();
        act(() => useProjectStore.getState().apply(next));
        samples.push(performance.now() - start);
      }
      lines.push(row(`${count} project-changed, mounted timeline`, samples));
      cleanup();
      useProjectStore.setState({ state: null });
    }
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
    console.log(lines.join("\n"));
  }, 120_000);
});
