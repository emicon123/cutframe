import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type EditPhase, MAX_TEXT_LEN, mockCommands } from "@/bindings";

import { clampTextLength, createTextGesture, firstLine, type TextGesture } from "./textGesture";

let frames: Map<number, FrameRequestCallback>;
let nextId: number;
let log: string[];
let typing: TextGesture;

function nextFrame() {
  const due = [...frames.values()];
  frames.clear();
  for (const callback of due) callback(0);
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

function send(value: string, phase: EditPhase): Promise<null> {
  log.push(`${phase} ${value}`);
  return Promise.resolve(null);
}

beforeEach(() => {
  log = [];
  frames = new Map();
  nextId = 1;
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
    const id = nextId++;
    frames.set(id, callback);
    return id;
  });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => frames.delete(id));
  mockCommands({
    cancelGesture: () => {
      log.push("cancel");
      return null;
    },
  });
  typing = createTextGesture(send);
});

afterEach(async () => {
  await typing.cancel();
  await settle();
  vi.unstubAllGlobals();
});

describe("createTextGesture", () => {
  it("sends at most one update per frame and commits the last text once", async () => {
    typing.input("H", false);
    typing.input("Hi", false);
    nextFrame();
    await settle();
    typing.input("Hi!", false);
    nextFrame();
    await settle();
    expect(await typing.commit()).toBe(true);
    await settle();
    expect(log).toEqual(["update Hi", "update Hi!", "commit Hi!"]);
    expect(typing.active).toBe(false);
  });

  it("sends nothing when nothing was typed", async () => {
    expect(await typing.commit()).toBe(false);
    await typing.cancel();
    await settle();
    expect(log).toEqual([]);
  });

  it("waits for an IME composition to end", async () => {
    typing.input("n", true);
    typing.input("ni", true);
    nextFrame();
    await settle();
    expect(log).toEqual([]);
    typing.compositionEnd("你");
    nextFrame();
    await settle();
    await typing.commit();
    await settle();
    expect(log).toEqual(["update 你", "commit 你"]);
  });

  it("cancels on request, restoring the text in Rust", async () => {
    typing.input("draft", false);
    nextFrame();
    await settle();
    await typing.cancel();
    await settle();
    expect(log).toEqual(["update draft", "cancel"]);
    expect(await typing.commit()).toBe(false);
  });

  it("starts a new gesture after a commit", async () => {
    typing.input("a", false);
    await typing.commit();
    typing.input("ab", false);
    await typing.commit();
    await settle();
    expect(log).toEqual(["commit a", "commit ab"]);
  });
});

describe("clampTextLength", () => {
  it("keeps text within the byte limit untouched", () => {
    expect(clampTextLength("Zażółć gęślą jaźń")).toBe("Zażółć gęślą jaźń");
    expect(clampTextLength("x".repeat(MAX_TEXT_LEN))).toHaveLength(MAX_TEXT_LEN);
  });

  it("cuts by UTF-8 bytes, never inside a character", () => {
    // "ż" is 2 bytes, "😀" 4 bytes (two UTF-16 units).
    expect(clampTextLength("ażb", 3)).toBe("aż");
    expect(clampTextLength("ażb", 2)).toBe("a");
    expect(clampTextLength("a😀b", 4)).toBe("a");
    expect(clampTextLength("a😀b", 5)).toBe("a😀");
    expect(clampTextLength("x".repeat(MAX_TEXT_LEN + 5))).toHaveLength(MAX_TEXT_LEN);
  });
});

describe("firstLine", () => {
  it("is the first non-empty line, trimmed", () => {
    expect(firstLine("Hello\nworld")).toBe("Hello");
    expect(firstLine("\n  \n  Title  \nsub")).toBe("Title");
    expect(firstLine("")).toBe("");
    expect(firstLine(" \n ")).toBe("");
  });
});
