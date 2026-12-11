import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type FontFamilyInfo, mockCommands, type TextStyle } from "@/bindings";
import { resetFonts } from "@/features/text/fonts";
import { TEXT_STYLE, textSource } from "@/features/text/testStyle";
import { t } from "@/i18n";
import { useProjectStore } from "@/stores/projectStore";
import { clearSelection, setSelection } from "@/stores/selectionStore";

import { Inspector } from "./Inspector";
import { clip, projectState, track, visual } from "./testProject";

/** Every command the inspector sent, as `[command, args]`. */
let calls: [string, unknown][];

const FONTS: FontFamilyInfo[] = [
  { family: "Anton", source: "bundled", styles: [{ weight: 400, italic: false }] },
  { family: "Noto Sans", source: "bundled", styles: [{ weight: 400, italic: false }] },
  { family: "Arial", source: "system", styles: [{ weight: 400, italic: false }] },
];

const title = (id: string, content: string, style: Partial<TextStyle> = {}) =>
  clip(id, { source: textSource(content, style), audio: null, visual: visual(), sourceDuration: null });

function show(selected: string[], locked = false) {
  const titles = [
    title("a", "Hello\nworld"),
    title("b", "Second", {
      font: { family: "Missing Font", weight: 700, italic: false },
      stroke: { enabled: true, color: "#ff0000ff", width: 0.2 },
    }),
  ];
  useProjectStore.setState({ state: projectState([track("titles", "text", titles, locked)]) });
  act(() => setSelection(selected));
  render(<Inspector />);
}

const section = (name: string) => within(screen.getByRole("region", { name }));
const tt = t.inspector.text;

const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));

/** The `setTextStyle` calls as `[clips, value, phase]`. */
const styleCalls = () =>
  calls
    .filter(([name]) => name === "setTextStyle")
    .map(([, args]) => {
      const { clips, value, phase } = args as { clips: string[]; value: unknown; phase: string };
      return [clips, value, phase];
    });

beforeEach(() => {
  calls = [];
  resetFonts();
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
    setText: (args) => (calls.push(["setText", args]), null),
    setTextStyle: (args) => (calls.push(["setTextStyle", args]), null),
    listFonts: () => FONTS,
    cancelGesture: () => null,
  });
});

afterEach(() => {
  act(() => clearSelection());
  useProjectStore.setState({ state: null });
  vi.unstubAllGlobals();
});

describe("Text inspector sections (F2.02-F2.12)", () => {
  it("shows the text and style sections, and Transform, for a title", () => {
    show(["a"]);
    for (const name of [tt.title, tt.font.title, tt.paragraph.title, tt.stroke.title, tt.glow.title])
      expect(screen.getByRole("region", { name })).toBeTruthy();
    expect(screen.getByRole("region", { name: t.inspector.transform.title })).toBeTruthy();
    const content = screen.getByLabelText<HTMLTextAreaElement>(tt.content);
    expect(content.value).toBe("Hello\nworld");
  });

  it("edits the content as one setText commit on blur", async () => {
    show(["a"]);
    const content = screen.getByLabelText(tt.content);
    fireEvent.change(content, { target: { value: "Hi there" } });
    fireEvent.blur(content);
    await settle();
    expect(calls).toEqual([["setText", { clip: "a", content: "Hi there", phase: "commit" }]]);
  });

  it("hides the content field for several titles but styles all of them", async () => {
    show(["a", "b"]);
    expect(screen.queryByLabelText(tt.content)).toBeNull();
    fireEvent.click(section(tt.font.title).getByRole("button", { name: tt.font.italic }));
    await settle();
    expect(styleCalls()).toEqual([[["a", "b"], { key: "italic", value: true }, "commit"]]);
  });

  it("toggles bold as weight 700 / 400 and shows mixed weights as mixed", async () => {
    show(["a"]);
    fireEvent.click(screen.getByRole("button", { name: tt.font.bold }));
    await settle();
    expect(styleCalls()).toEqual([[["a"], { key: "weight", value: 700 }, "commit"]]);
    act(() => setSelection(["a", "b"]));
    const bold = screen.getByRole("button", { name: tt.font.bold });
    expect(bold.getAttribute("aria-pressed")).toBe("mixed");
  });

  it("sends a typed size in canvas pixels as a fraction of the canvas height", async () => {
    show(["a"]);
    const size = screen.getByLabelText<HTMLInputElement>(tt.font.size, { selector: "input" });
    expect(size.value).toBe("86");
    fireEvent.change(size, { target: { value: "108" } });
    fireEvent.blur(size);
    await settle();
    expect(styleCalls()).toEqual([[["a"], { key: "size", value: 0.1 }, "commit"]]);
  });

  it("bends the text with the Curve slider in percent and straightens it with reset (F2.15)", async () => {
    show(["a"]);
    const curve = screen.getByLabelText<HTMLInputElement>(tt.paragraph.curve, { selector: "input" });
    expect(curve.value).toBe("0");
    const reset = screen.getByRole("button", { name: tt.paragraph.resetCurve });
    expect(reset).toHaveProperty("disabled", true);
    fireEvent.change(curve, { target: { value: "-45" } });
    fireEvent.blur(curve);
    await settle();
    expect(styleCalls()).toEqual([[["a"], { key: "curve", value: -0.45 }, "commit"]]);
  });

  it("offers Save style… for one title", () => {
    show(["a"]);
    expect(screen.getByRole("button", { name: tt.saveStyle })).toBeTruthy();
  });

  it("sets case and alignment with one commit each", async () => {
    show(["a"]);
    fireEvent.change(screen.getByLabelText(tt.font.case), { target: { value: "upper" } });
    fireEvent.click(screen.getByRole("button", { name: tt.paragraph.aligns.left }));
    // The current alignment sends nothing.
    fireEvent.click(screen.getByRole("button", { name: tt.paragraph.aligns.center }));
    await settle();
    expect(styleCalls()).toEqual([
      [["a"], { key: "case", value: "upper" }, "commit"],
      [["a"], { key: "align", value: "left" }, "commit"],
    ]);
  });

  it("sends the primary title's sub-style with the edited field on a mixed selection", async () => {
    // "b" is selected first, so its stroke is the base; a mixed switch turns on.
    show(["b", "a"]);
    const stroke = section(tt.stroke.title);
    const toggle = stroke.getByLabelText<HTMLInputElement>(tt.stroke.enabled);
    expect(toggle.indeterminate).toBe(true);
    fireEvent.click(toggle);
    await settle();
    expect(styleCalls()).toEqual([
      [["a", "b"], { key: "stroke", value: { enabled: true, color: "#ff0000ff", width: 0.2 } }, "commit"],
    ]);
  });

  it("shows an effect's fields only while it is on", async () => {
    show(["a"]);
    const shadow = section(tt.shadow.title);
    expect(shadow.queryByLabelText(tt.shadow.blur, { selector: "input" })).toBeNull();
    fireEvent.click(shadow.getByLabelText(tt.shadow.enabled));
    await settle();
    expect(styleCalls()).toEqual([
      [["a"], { key: "shadow", value: { ...TEXT_STYLE.shadow, enabled: true } }, "commit"],
    ]);
  });

  it("sets an effect colour's opacity through the alpha", async () => {
    show(["b"]);
    const opacity = section(tt.stroke.title).getByLabelText<HTMLInputElement>(tt.stroke.opacity, {
      selector: "input",
    });
    expect(opacity.value).toBe("100");
    fireEvent.change(opacity, { target: { value: "50" } });
    fireEvent.blur(opacity);
    await settle();
    expect(styleCalls()).toEqual([
      [["b"], { key: "stroke", value: { enabled: true, color: "#ff000080", width: 0.2 } }, "commit"],
    ]);
  });

  it("turns the gradient on inside the fill", async () => {
    show(["a"]);
    fireEvent.click(section(tt.gradient.title).getByLabelText(tt.gradient.enabled));
    await settle();
    expect(styleCalls()).toEqual([
      [
        ["a"],
        {
          key: "fill",
          value: { ...TEXT_STYLE.fill, gradient: { ...TEXT_STYLE.fill.gradient, enabled: true } },
        },
        "commit",
      ],
    ]);
  });

  it("picks a font family from the grouped, searchable list", async () => {
    show(["a"]);
    const font = section(tt.font.title);
    fireEvent.click(font.getByRole("button", { name: t.text.fonts.choose("Noto Sans") }));
    await settle();
    expect(font.getByRole("group", { name: t.text.fonts.groups.system })).toBeTruthy();
    fireEvent.change(font.getByLabelText(t.text.fonts.search), { target: { value: "ant" } });
    await settle();
    expect(font.queryByRole("button", { name: "Arial" })).toBeNull();
    fireEvent.click(font.getByRole("button", { name: "Anton" }));
    await settle();
    expect(styleCalls()).toEqual([[["a"], { key: "fontFamily", value: "Anton" }, "commit"]]);
  });

  it("badges a family that is not installed", async () => {
    show(["b"]);
    await settle();
    expect(screen.getByText(t.text.fonts.missing)).toBeTruthy();
    act(() => setSelection(["a"]));
    expect(screen.queryByText(t.text.fonts.missing)).toBeNull();
  });

  it("disables the controls of a title on a locked track", () => {
    show(["a"], true);
    expect(screen.getByLabelText<HTMLTextAreaElement>(tt.content).disabled).toBe(true);
    expect(screen.getByRole<HTMLButtonElement>("button", { name: tt.font.bold }).disabled).toBe(true);
  });
});
