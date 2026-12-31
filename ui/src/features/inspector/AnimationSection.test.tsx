import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { type EffectInfo_Serialize, mockCommands } from "@/bindings";
import { useLibraryStore } from "@/features/library/libraryStore";
import { textSource } from "@/features/text/testStyle";
import { t } from "@/i18n";
import { useProjectStore } from "@/stores/projectStore";
import { clearSelection, setSelection } from "@/stores/selectionStore";

import { Inspector } from "./Inspector";
import { clip, projectState, S, track, visual } from "./testProject";

/** Every command the inspector sent, as `[command, args]`. */
let calls: [string, unknown][];

const tr = t.inspector.animation;

function effect(
  id: string,
  slots: EffectInfo_Serialize["slots"],
  name: Record<string, string>,
  looping = false,
): EffectInfo_Serialize {
  return {
    id,
    version: 1,
    kind: "animation",
    category: "other",
    name,
    description: null,
    tags: {},
    params: [],
    preview: null,
    defaultDuration: 500,
    looping,
    textOnly: false,
    matte: false,
    faces: false,
    slots,
    hidden: false,
  };
}

const EFFECTS: EffectInfo_Serialize[] = [
  effect("fade-in", ["in"], { en: "Fade in" }),
  effect("slide-out-left", ["out"], { en: "Slide out" }),
  effect("ken-burns", ["combo"], { en: "Ken Burns" }),
];

function show(clips = [clip("video", { visual: visual() })]) {
  useProjectStore.setState({
    state: projectState([track("main", "video", clips)]),
  });
  act(() => setSelection(["video"]));
  render(<Inspector />);
}

const section = () => within(screen.getByRole("region", { name: tr.title }));

beforeEach(() => {
  calls = [];
  clearSelection();
  // Radix measures the slider thumb; jsdom has no ResizeObserver.
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  useLibraryStore.setState({ effects: EFFECTS, status: "ready" });
  mockCommands({
    setClipAnimation: (args) => {
      calls.push(["setClipAnimation", args]);
      return null;
    },
    setClipAnimationDuration: (args) => {
      calls.push(["setClipAnimationDuration", args]);
      return null;
    },
  });
});

describe("AnimationSection (F2.48–F2.52)", () => {
  it("sets a slot", () => {
    show();
    const select = section().getByLabelText<HTMLSelectElement>(tr.slots.in, {
      selector: "select",
    });
    fireEvent.change(select, { target: { value: "fade-in" } });
    expect(calls).toContainEqual([
      "setClipAnimation",
      { clips: ["video"], slot: "in", effect: "fade-in", duration: null },
    ]);
  });

  it("clears a slot", () => {
    show([
      clip("video", {
        visual: visual(),
        animations: { in: { effect: { id: "fade-in", version: 1 }, duration: S / 2 } },
      }),
    ]);
    fireEvent.click(section().getByRole("button", { name: tr.clear(tr.slots.in) }));
    expect(calls).toContainEqual([
      "setClipAnimation",
      { clips: ["video"], slot: "in", effect: null, duration: null },
    ]);
  });

  it("offers only the packages that fill the slot", () => {
    show();
    const options = Array.from(
      section().getByLabelText(tr.slots.in, { selector: "select" }).querySelectorAll("option"),
    ).map((option) => option.textContent);
    expect(options).toEqual([tr.none, "Fade in"]);
  });

  it("edits the duration of an in animation", () => {
    show([
      clip("video", {
        visual: visual(),
        animations: { in: { effect: { id: "fade-in", version: 1 }, duration: S / 2 } },
      }),
    ]);
    const input = section().getByTestId<HTMLInputElement>("animation-in-duration");
    expect(input.value).toBe("0.5");
    fireEvent.change(input, { target: { value: "1" } });
    fireEvent.keyDown(input, { key: "Enter" });
    fireEvent.blur(input);
    expect(calls).toContainEqual([
      "setClipAnimationDuration",
      { clips: ["video"], slot: "in", duration: S, phase: "commit" },
    ]);
  });

  it("applies a combo and leaves in and out selectable", () => {
    show([
      clip("video", {
        visual: visual(),
        animations: { combo: { effect: { id: "ken-burns", version: 1 }, duration: 4 * S } },
      }),
    ]);
    const inSelect = section().getByLabelText<HTMLSelectElement>(tr.slots.in, {
      selector: "select",
    });
    // Rust clears in/out when a combo is set (design §6), so the select stays usable.
    expect(inSelect.disabled).toBe(false);
    // A non-looping combo has no editable duration.
    expect(section().queryByTestId("animation-combo-duration")).toBeNull();
    expect(section().getByText(tr.wholeClip)).toBeTruthy();
  });

  it("says when in + out is scaled to fit a short clip", () => {
    show([
      clip("video", {
        visual: visual(),
        duration: S / 2,
        animations: {
          in: { effect: { id: "fade-in", version: 1 }, duration: S / 2 },
          out: { effect: { id: "slide-out-left", version: 1 }, duration: S / 2 },
        },
      }),
    ]);
    expect(section().getAllByText(tr.scaled).length).toBeGreaterThan(0);
  });

  it("offers text reveals (textOnly) only when every selected clip is a title", () => {
    useLibraryStore.setState({
      effects: [...EFFECTS, { ...effect("typewriter", ["in"], { en: "Typewriter" }), textOnly: true }],
      status: "ready",
    });
    const options = () =>
      Array.from(
        section().getByLabelText<HTMLSelectElement>(tr.slots.in, { selector: "select" }).options,
      ).map((option) => option.value);
    show();
    expect(options()).not.toContain("typewriter");
    cleanup();
    show([clip("video", { visual: visual(), source: textSource("Hi"), audio: null })]);
    expect(options()).toContain("typewriter");
  });
});
