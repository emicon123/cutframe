import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { type ClipView_Serialize, type MediaView_Serialize, mockCommands } from "@/bindings";
import { t } from "@/i18n";

import { hasMotionEffects, MotionSection } from "./MotionSection";
import { clip, projectState, track, visual } from "./testProject";

const tm = t.inspector.motion;
const video = { id: "v", kind: "video", status: "online" } as unknown as MediaView_Serialize;
const freeze = { kind: "freeze", media: "v", sourceTime: 0 } as const;
const film = (id: string, overrides: Partial<ClipView_Serialize> = {}) =>
  clip(id, { visual: visual(), ...overrides });
const item = (each: ClipView_Serialize, media: MediaView_Serialize | null = video, locked = false) => ({
  clip: each,
  track: { ...track("main", "video", [each]), locked },
  media,
});

let calls: unknown[];
const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));

function show(...items: ReturnType<typeof item>[]) {
  const { project } = projectState(items.map((each) => each.track));
  return render(<MotionSection targets={items} project={project} />);
}

beforeEach(() => {
  calls = [];
  // Radix measures the slider thumb; jsdom has no ResizeObserver.
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  mockCommands({ setClipProperty: (args) => (calls.push(args), null) });
});

describe("MotionSection (F3.35-F3.37, F3.42)", () => {
  it("is for clips of video files and their freeze frames", () => {
    expect(hasMotionEffects(item(film("a")))).toBe(true);
    expect(hasMotionEffects(item(film("a", { source: freeze })))).toBe(true);
    expect(hasMotionEffects(item(film("a"), { ...video, kind: "image" }))).toBe(false);
    expect(hasMotionEffects(item(clip("a", { visual: null })))).toBe(false);
    const loop = { kind: "media", media: "v", sourceIn: 0, speed: 100, reverse: false, loopLen: 5 } as const;
    expect(hasMotionEffects(item(film("a", { source: loop })))).toBe(false);
  });

  it("chooses what shows between frames, for every selected clip in one step", async () => {
    show(item(film("a")), item(film("b")));
    expect(screen.getByTestId("motion-between-off")).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByTestId("motion-between-hint")).toHaveTextContent(tm.hints.off);
    fireEvent.click(screen.getByRole("button", { name: tm.choices.flow }));
    await settle();
    expect(calls).toEqual([
      {
        clips: ["a", "b"],
        value: { property: "frameInterpolation", value: "flow" },
        at: null,
        phase: "commit",
      },
    ]);
  });

  it("sets motion blur and noise reduction in percent", async () => {
    const frameFx = { interpolation: "blend", motionBlur: 0.25, denoise: 0 } as const;
    show(item(film("a", { visual: visual({ frameFx }) })));
    expect(screen.getByTestId("motion-between-blend")).toHaveAttribute("aria-pressed", "true");
    const blur = screen.getByTestId("motion-blur");
    expect(blur).toHaveValue("25");
    fireEvent.change(blur, { target: { value: "50" } });
    fireEvent.keyDown(blur, { key: "Enter" });
    fireEvent.blur(blur);
    const denoise = screen.getByTestId("motion-denoise");
    fireEvent.change(denoise, { target: { value: "70" } });
    fireEvent.blur(denoise);
    await settle();
    expect(calls).toMatchObject([
      { value: { property: "motionBlur", value: 0.5 }, phase: "commit" },
      { value: { property: "videoDenoise", value: 0.7 }, phase: "commit" },
    ]);
  });

  it("shows mixed values, and only the noise of a freeze frame", () => {
    const flow = visual({ frameFx: { interpolation: "flow", motionBlur: 0, denoise: 0 } });
    const { unmount } = show(item(film("a")), item(film("b", { visual: flow })));
    for (const choice of ["off", "blend", "flow"]) {
      expect(screen.getByTestId(`motion-between-${choice}`)).toHaveAttribute("aria-pressed", "false");
    }
    unmount();
    show(item(film("a", { source: freeze }), video, true));
    expect(screen.queryByTestId("motion-between-off")).toBeNull();
    expect(screen.queryByTestId("motion-blur")).toBeNull();
    expect(screen.getByTestId("motion-denoise")).toBeDisabled();
  });
});
