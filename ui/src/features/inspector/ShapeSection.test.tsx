import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { mockCommands, type ShapeKind, type ShapeStyle_Serialize } from "@/bindings";
import { t } from "@/i18n";
import { useProjectStore } from "@/stores/projectStore";
import { clearSelection, setSelection } from "@/stores/selectionStore";

import { Inspector } from "./Inspector";
import { clip, projectState, track, visual } from "./testProject";

/** Every command the inspector sent, as `[command, args]`. */
let calls: [string, unknown][];

const ts = t.inspector.shape;

const shape = (id: string, kind: ShapeKind, style: Partial<ShapeStyle_Serialize> = {}) =>
  clip(id, {
    source: {
      kind: "shape",
      style: {
        kind,
        size: { x: 0.4, y: 0.25 },
        cornerRadius: 0,
        fill: "#ffffffff",
        stroke: null,
        ...style,
      },
    },
    visual: visual(),
    audio: null,
    sourceDuration: null,
  });

function show(selected: string[], clips = [shape("a", "rectangle")], locked = false) {
  useProjectStore.setState({ state: projectState([track("shapes", "video", clips, locked)]) });
  act(() => setSelection(selected));
  render(<Inspector />);
}

const section = () => within(screen.getByRole("region", { name: ts.title }));

/** The `setShapeStyle` calls as `[clips, value, phase]`. */
const styleCalls = () =>
  calls
    .filter(([name]) => name === "setShapeStyle")
    .map(([, args]) => {
      const { clips, value, phase } = args as { clips: string[]; value: unknown; phase: string };
      return [clips, value, phase];
    });

const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));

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
  vi.stubGlobal("requestAnimationFrame", () => 0);
  vi.stubGlobal("cancelAnimationFrame", () => undefined);
  mockCommands({
    setShapeStyle: (args) => (calls.push(["setShapeStyle", args]), null),
    listEffects: () => [],
    cancelGesture: () => null,
  });
});

afterEach(() => {
  act(() => clearSelection());
  useProjectStore.setState({ state: null });
  vi.unstubAllGlobals();
});

describe("Shape inspector section (F2.75)", () => {
  it("shows the kind as a label and the box, radius and paints", () => {
    show(["a"]);
    expect(section().getByTestId("inspector-shape-kind").textContent).toBe(ts.kinds.rectangle);
    expect(section().getByLabelText<HTMLInputElement>(ts.height, { selector: "input" }).value).toBe("25");
    expect(section().getByLabelText<HTMLInputElement>(ts.width, { selector: "input" }).value).toBe("40");
    expect(section().getByLabelText<HTMLInputElement>(ts.cornerRadius, { selector: "input" }).value).toBe(
      "0",
    );
    expect(section().getByLabelText(ts.fill.enabled)).toBeTruthy();
  });

  it("hides the corner radius for the kinds that ignore it", () => {
    show(["a"], [shape("a", "ellipse")]);
    expect(section().getByTestId("inspector-shape-kind").textContent).toBe(ts.kinds.ellipse);
    expect(section().queryByLabelText(ts.cornerRadius, { selector: "input" })).toBeNull();
  });

  it("sends a typed width as the primary's whole box", async () => {
    show(["a"]);
    const width = section().getByLabelText<HTMLInputElement>(ts.width, { selector: "input" });
    fireEvent.change(width, { target: { value: "50" } });
    fireEvent.blur(width);
    await settle();
    expect(styleCalls()).toEqual([[["a"], { key: "size", value: { x: 0.5, y: 0.25 } }, "commit"]]);
  });

  it("turns the stroke on with a default paint, and keeps the fill on", async () => {
    show(["a"]);
    fireEvent.click(section().getByLabelText(ts.stroke.enabled));
    await settle();
    expect(styleCalls()).toEqual([
      [["a"], { key: "stroke", value: { color: "#000000ff", width: 0.002 } }, "commit"],
    ]);
  });

  it("does not switch off the only remaining paint", () => {
    show(["a"]);
    expect(section().getByLabelText<HTMLInputElement>(ts.fill.enabled).disabled).toBe(true);
    expect(section().getByLabelText<HTMLInputElement>(ts.stroke.enabled).disabled).toBe(false);
  });

  it("edits every selected shape and shows the kind as mixed", async () => {
    show(
      ["a", "b"],
      [
        shape("a", "rectangle", { size: { x: 0.4, y: 0.25 } }),
        shape("b", "ellipse", { size: { x: 0.3, y: 0.3 } }),
      ],
    );
    expect(section().getByTestId("inspector-shape-kind").textContent).toBe(t.inspector.mixed);
    expect(section().queryByLabelText(ts.cornerRadius, { selector: "input" })).toBeNull();
    fireEvent.click(section().getByLabelText(ts.fill.enabled));
    await settle();
    // "a" is the primary shape, so both get its size; the fill of both goes off.
    expect(styleCalls()).toEqual([[["a", "b"], { key: "fill", value: null }, "commit"]]);
  });

  it("disables the controls of a shape on a locked track", () => {
    show(["a"], [shape("a", "rectangle")], true);
    expect(section().getByLabelText<HTMLInputElement>(ts.width, { selector: "input" }).disabled).toBe(true);
    expect(section().getByLabelText<HTMLInputElement>(ts.stroke.enabled).disabled).toBe(true);
  });
});
