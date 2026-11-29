import { describe, expect, it } from "vitest";

import { type IpcError, mockCommands } from "@/bindings";
import { t } from "@/i18n";
import { useToastStore } from "@/stores/toastStore";

import { exportedFileErrorToast, isImagePath, openLabel, runExportedFileAction } from "./exportedFile";

const error = (kind: IpcError["kind"]): IpcError => ({ kind, message: "English detail" });

/** Tauri rejects a failed command with the serialized `IpcError` itself, not an `Error`. */
function rejectWith(kind: IpcError["kind"]): Promise<never> {
  // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- see above
  return Promise.reject(error(kind));
}

describe("exported file buttons", () => {
  it("plays videos and audio and opens images", () => {
    expect(openLabel("D:\\V\\Trip.mp4")).toBe(t.export.fileActions.play);
    expect(openLabel("D:\\V\\Trip.m4a")).toBe(t.export.fileActions.play);
    expect(openLabel("D:\\V\\Trip.PNG")).toBe(t.export.fileActions.open);
    expect(isImagePath("D:\\V\\Trip.jpg")).toBe(true);
    expect(isImagePath("D:\\V\\Trip.wav")).toBe(false);
  });

  it("calls reveal and open with the exported path", async () => {
    const calls: string[] = [];
    mockCommands({
      revealExportedFile: ({ path }) => {
        calls.push(`reveal ${path}`);
        return null;
      },
      openExportedFile: ({ path }) => {
        calls.push(`open ${path}`);
        return null;
      },
    });
    await runExportedFileAction("D:\\V\\Trip.mp4", "reveal");
    await runExportedFileAction("D:\\V\\Trip.mp4", "open");
    expect(calls).toEqual(["reveal D:\\V\\Trip.mp4", "open D:\\V\\Trip.mp4"]);
    expect(useToastStore.getState().toasts).toEqual([]);
  });

  it("toasts a failure in words", async () => {
    mockCommands({ openExportedFile: () => rejectWith("fileNotFound") });
    await runExportedFileAction("D:\\V\\Trip.mp4", "open");
    expect(useToastStore.getState().toasts).toMatchObject([
      { tone: "error", text: t.export.fileActions.missing("Trip.mp4") },
    ]);
  });

  it("words every error kind of reveal and open, never the English detail", () => {
    const path = "D:\\V\\Trip.png";
    expect(exportedFileErrorToast(error("unavailable"), path, "reveal").text).toBe(
      t.export.fileActions.revealUnavailable,
    );
    expect(exportedFileErrorToast(error("unavailable"), path, "open").text).toBe(
      t.export.fileActions.openUnavailable,
    );
    // A path no export of this session produced: should not happen from the buttons.
    expect(exportedFileErrorToast(error("invalidEdit"), path, "open")).toMatchObject({
      tone: "error",
      text: t.export.fileActions.openFailed,
      detail: t.errors.kinds.invalidEdit,
    });
    expect(exportedFileErrorToast(error("io"), path, "reveal")).toMatchObject({
      text: t.export.fileActions.revealFailed,
      action: "openLogs",
    });
    for (const kind of ["fileNotFound", "unavailable", "invalidEdit", "io"] as const) {
      const toast = exportedFileErrorToast(error(kind), path, "reveal");
      expect(`${toast.text} ${toast.detail ?? ""}`).not.toContain("English detail");
    }
  });
});
