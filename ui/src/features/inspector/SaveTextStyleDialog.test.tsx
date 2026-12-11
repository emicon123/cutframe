import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";

import { mockCommands, type TextPreset } from "@/bindings";
import { resetTextPresets, useTextPresetStore } from "@/features/text/textPresetStore";
import { TEXT_STYLE } from "@/features/text/testStyle";
import { t } from "@/i18n";
import { useAppStore } from "@/stores/appStore";

import { SaveTextStyleButton, validStyleName } from "./SaveTextStyleDialog";

const ti = t.inspector.text;
const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 0)));
let saved: { clip: string; name: string }[];

beforeEach(() => {
  saved = [];
  resetTextPresets();
  mockCommands({
    saveTextPreset: ({ clip, name }) => {
      saved.push({ clip, name });
      const preset: TextPreset = { id: "p1", name, style: TEXT_STYLE };
      return [preset];
    },
  });
});

describe("Save style… (F2.17)", () => {
  it("validates the name: trimmed, 1 to 64 characters", () => {
    expect(validStyleName("  My style ")).toBe("My style");
    expect(validStyleName("   ")).toBeNull();
    expect(validStyleName("x".repeat(64))).toBe("x".repeat(64));
    expect(validStyleName("x".repeat(65))).toBeNull();
  });

  it("saves the clip's style under the typed name and refreshes My styles", async () => {
    render(<SaveTextStyleButton clip="t1" />);
    fireEvent.click(screen.getByRole("button", { name: ti.saveStyle }));
    const save = screen.getByRole("button", { name: ti.save });
    expect(save).toHaveProperty("disabled", true);
    fireEvent.change(screen.getByRole("textbox", { name: ti.styleName }), {
      target: { value: " Headline " },
    });
    fireEvent.click(save);
    await settle();
    expect(saved).toEqual([{ clip: "t1", name: "Headline" }]);
    expect(useTextPresetStore.getState().presets?.map((p) => p.name)).toEqual(["Headline"]);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(useAppStore.getState().previewOccluders).toBe(0);
  });

  it("cancels without saving", () => {
    render(<SaveTextStyleButton clip="t1" />);
    fireEvent.click(screen.getByRole("button", { name: ti.saveStyle }));
    fireEvent.click(screen.getAllByRole("button", { name: ti.cancel })[0] as HTMLElement);
    expect(saved).toEqual([]);
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});
