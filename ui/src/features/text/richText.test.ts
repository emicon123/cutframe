import { describe, expect, it } from "vitest";

import type { TextSpan } from "@/bindings";

import {
  colorAt,
  nextSizeStep,
  selectionRange,
  sizeAt,
  sizeValue,
  spanStateIn,
  toggleValue,
  utf16ToUtf8,
} from "./richText";
import { TEXT_STYLE } from "./testStyle";

describe("UTF-16 selection to UTF-8 bytes (F2.14)", () => {
  it("counts Polish letters as two bytes and emoji (surrogate pairs) as four", () => {
    const text = "Źdźbło 🎬 ok";
    expect(utf16ToUtf8(text, 0)).toBe(0);
    expect(utf16ToUtf8(text, 1)).toBe(2); // Ź
    expect(utf16ToUtf8(text, 6)).toBe(9); // Źdźbło: Ź ź ł are two bytes each
    expect(utf16ToUtf8(text, 9)).toBe(14); // space + 🎬 (2 UTF-16 units, 4 bytes)
    expect(utf16ToUtf8(text, text.length)).toBe(new TextEncoder().encode(text).length);
    expect(utf16ToUtf8(text, 999)).toBe(new TextEncoder().encode(text).length);
  });

  it("gives null for an empty selection and orders a backwards one", () => {
    expect(selectionRange("Hello", 2, 2)).toBeNull();
    expect(selectionRange("Hello", 4, 1)).toEqual({ start: 1, end: 4 });
    expect(selectionRange("ąbc", 0, 1)).toEqual({ start: 0, end: 2 });
  });
});

const span = (start: number, end: number, style: TextSpan["style"]): TextSpan => ({ start, end, style });

describe("span state of a selection", () => {
  const spans = [span(0, 5, { weight: 700 }), span(5, 8, { italic: true })];

  it("is on, off or mixed per glyph, the clip style filling the gaps", () => {
    expect(spanStateIn(spans, { start: 0, end: 5 }, "bold", TEXT_STYLE)).toBe("on");
    expect(spanStateIn(spans, { start: 1, end: 3 }, "bold", TEXT_STYLE)).toBe("on");
    expect(spanStateIn(spans, { start: 3, end: 7 }, "bold", TEXT_STYLE)).toBe("mixed");
    expect(spanStateIn(spans, { start: 8, end: 10 }, "bold", TEXT_STYLE)).toBe("off");
    expect(spanStateIn(spans, { start: 5, end: 8 }, "italic", TEXT_STYLE)).toBe("on");
    expect(spanStateIn(spans, { start: 5, end: 9 }, "italic", TEXT_STYLE)).toBe("mixed");
    expect(spanStateIn([], { start: 0, end: 3 }, "underline", { ...TEXT_STYLE, underline: true })).toBe("on");
  });

  it("toggles to the clip's value by dropping the override", () => {
    expect(toggleValue("off", "bold", TEXT_STYLE)).toEqual({ key: "weight", value: 700 });
    expect(toggleValue("mixed", "bold", TEXT_STYLE)).toEqual({ key: "weight", value: 700 });
    expect(toggleValue("on", "bold", TEXT_STYLE)).toEqual({ key: "weight", value: null });
    const bold = { ...TEXT_STYLE, font: { ...TEXT_STYLE.font, weight: 700 } };
    expect(toggleValue("on", "bold", bold)).toEqual({ key: "weight", value: 400 });
    expect(toggleValue("off", "bold", bold)).toEqual({ key: "weight", value: null });
    expect(toggleValue("off", "italic", TEXT_STYLE)).toEqual({ key: "italic", value: true });
    expect(toggleValue("on", "underline", TEXT_STYLE)).toEqual({ key: "underline", value: null });
  });

  it("reads the size and colour at the start of the selection", () => {
    const sized = [span(2, 4, { size: 1.5, color: "#ff0000ff" })];
    expect(sizeAt(sized, { start: 2, end: 6 })).toBe(1.5);
    expect(sizeAt(sized, { start: 0, end: 6 })).toBe(1);
    expect(colorAt(sized, { start: 3, end: 4 }, TEXT_STYLE)).toBe("#ff0000ff");
    expect(colorAt(sized, { start: 4, end: 6 }, TEXT_STYLE)).toBe(TEXT_STYLE.fill.color);
  });
});

describe("size steps", () => {
  it("walks 0.5 … 3 and stops at the ends", () => {
    expect(nextSizeStep(1, 1)).toBe(1.25);
    expect(nextSizeStep(1, -1)).toBe(0.75);
    expect(nextSizeStep(3, 1)).toBeNull();
    expect(nextSizeStep(0.5, -1)).toBeNull();
    expect(nextSizeStep(1.1, 1)).toBe(1.25);
    expect(nextSizeStep(1.1, -1)).toBe(1);
  });

  it("drops the override at 1", () => {
    expect(sizeValue(1)).toEqual({ key: "size", value: null });
    expect(sizeValue(2)).toEqual({ key: "size", value: 2 });
  });
});
