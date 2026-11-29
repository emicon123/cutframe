import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { type EditPhase, mockCommands } from "@/bindings";

import { type ColorGesture, createColorGesture } from "./colorGesture";

let frames: Map<number, FrameRequestCallback>;
let nextId: number;
let log: string[];
let picker: ColorGesture<string>;

function nextFrame() {
  const due = [...frames.values()];
  frames.clear();
  for (const callback of due) callback(0);
}

/** Lets queued gesture calls run. */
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
  picker = createColorGesture<string>();
});

afterEach(async () => {
  picker.cancel();
  await settle();
  vi.unstubAllGlobals();
});

describe("createColorGesture", () => {
  it("sends updates while the picker is dragged and commits on change", async () => {
    picker.input("#110000ff", send);
    nextFrame();
    await settle();
    picker.input("#220000ff", send);
    picker.input("#330000ff", send);
    nextFrame();
    await settle();
    picker.change("#330000ff", send);
    await settle();
    expect(log).toEqual(["update #110000ff", "update #330000ff", "commit #330000ff"]);
  });

  it("commits once when the colour changes without a drag", async () => {
    picker.change("#00ff00ff", send);
    await settle();
    expect(log).toEqual(["commit #00ff00ff"]);
  });

  it("commits the last value when the input loses focus without a change event", async () => {
    picker.input("#440000ff", send);
    picker.blur();
    await settle();
    expect(log).toEqual(["commit #440000ff"]);
    picker.blur();
    await settle();
    expect(log).toEqual(["commit #440000ff"]);
  });

  it("starts a new gesture after a window blur cancelled the drag", async () => {
    picker.input("#550000ff", send);
    nextFrame();
    await settle();
    window.dispatchEvent(new Event("blur"));
    await settle();
    picker.input("#660000ff", send);
    nextFrame();
    await settle();
    picker.change("#660000ff", send);
    await settle();
    expect(log).toEqual(["update #550000ff", "cancel", "update #660000ff", "commit #660000ff"]);
  });

  it("cancels an open drag on unmount", async () => {
    picker.input("#770000ff", send);
    nextFrame();
    await settle();
    picker.cancel();
    await settle();
    expect(log).toEqual(["update #770000ff", "cancel"]);
  });
});
