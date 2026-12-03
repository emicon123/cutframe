import { ask, confirm, message, open, save } from "@tauri-apps/plugin-dialog";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  askDialog,
  confirmDialog,
  dialogQueue,
  messageDialog,
  openDialog,
  saveDialog,
  takeQueuedPaths,
} from "./dialogs";

vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn(() => Promise.resolve("C:\\native\\open.mp4")),
  save: vi.fn(() => Promise.resolve("C:\\native\\save.cutframe")),
  ask: vi.fn(() => Promise.resolve(true)),
  confirm: vi.fn(() => Promise.resolve(true)),
  message: vi.fn(() => Promise.resolve("Ok")),
}));

beforeEach(() => {
  dialogQueue.clear();
  for (const fn of [open, save, ask, confirm, message]) vi.mocked(fn).mockClear();
});

afterEach(() => vi.unstubAllEnvs());

describe("without VITE_E2E", () => {
  it("passes every call to the plugin and ignores the queue", async () => {
    dialogQueue.push({ kind: "open", value: "C:\\queued.mp4" }, { kind: "save", value: null });
    const options = { multiple: false, directory: false };

    await expect(openDialog(options)).resolves.toBe("C:\\native\\open.mp4");
    await expect(saveDialog({ defaultPath: "a" })).resolves.toBe("C:\\native\\save.cutframe");
    await expect(askDialog("Sure?")).resolves.toBe(true);
    await expect(confirmDialog("Sure?")).resolves.toBe(true);
    await expect(messageDialog("Done")).resolves.toBe("Ok");
    expect(takeQueuedPaths()).toBeUndefined();

    expect(open).toHaveBeenCalledWith(options);
    expect(save).toHaveBeenCalledWith({ defaultPath: "a" });
    expect(message).toHaveBeenCalledWith("Done", undefined);
    expect(dialogQueue.pending()).toHaveLength(2);
    expect(dialogQueue.requests()).toEqual([]);
  });
});

describe("with VITE_E2E=1", () => {
  beforeEach(() => vi.stubEnv("VITE_E2E", "1"));

  it("answers from the queue in order without opening native dialogs", async () => {
    dialogQueue.push(
      { kind: "open", value: "D:\\media\\clip.mp4" },
      { kind: "save", value: "D:\\out\\project.cutframe" },
      { kind: "ask", value: false },
      { kind: "confirm", value: true },
      { kind: "message", value: "Cancel" },
    );

    await expect(openDialog({ multiple: false })).resolves.toBe("D:\\media\\clip.mp4");
    await expect(saveDialog({ defaultPath: "x" })).resolves.toBe("D:\\out\\project.cutframe");
    await expect(askDialog("Sure?")).resolves.toBe(false);
    await expect(confirmDialog("Sure?")).resolves.toBe(true);
    await expect(messageDialog("Done")).resolves.toBe("Cancel");

    for (const fn of [open, save, ask, confirm, message]) expect(fn).not.toHaveBeenCalled();
    expect(dialogQueue.pending()).toEqual([]);
    expect(dialogQueue.requests().map((r) => [r.kind, r.answered])).toEqual([
      ["open", true],
      ["save", true],
      ["ask", true],
      ["confirm", true],
      ["message", true],
    ]);
  });

  it("shapes an open answer to the options and passes Cancel through", async () => {
    dialogQueue.push(
      { kind: "open", value: "D:\\a.mp4" },
      { kind: "open", value: ["D:\\b.mp4", "D:\\c.mp4"] },
      { kind: "open", value: null },
    );
    await expect(openDialog({ multiple: true })).resolves.toEqual(["D:\\a.mp4"]);
    await expect(openDialog({ multiple: false })).resolves.toBe("D:\\b.mp4");
    await expect(openDialog({ directory: true })).resolves.toBeNull();
  });

  it("falls back to the native dialog when the queue is empty", async () => {
    await expect(openDialog()).resolves.toBe("C:\\native\\open.mp4");
    expect(open).toHaveBeenCalledOnce();
    expect(dialogQueue.requests()).toEqual([{ kind: "open", options: undefined, answered: false }]);
  });

  it("rejects when the next answer is for another kind of dialog", async () => {
    dialogQueue.push({ kind: "save", value: "D:\\x.cutframe" });
    await expect(openDialog()).rejects.toThrow(/"open" dialog opened, but the next answer is for "save"/);
    expect(open).not.toHaveBeenCalled();
    expect(dialogQueue.pending()).toHaveLength(1);
  });

  it("gives Rust-opened file dialogs the queued paths", () => {
    dialogQueue.push({ kind: "open", value: "D:\\one.mp4" }, { kind: "open", value: null });
    expect(takeQueuedPaths()).toEqual(["D:\\one.mp4"]);
    expect(takeQueuedPaths()).toEqual([]);
    expect(takeQueuedPaths()).toBeUndefined();
  });
});
