import { commands } from "@/bindings";
import { t } from "@/i18n";
import { errorToast, isIpcError, logError } from "@/ipc/errors";
import { baseName } from "@/lib/fileName";
import { showToast, type ToastInput } from "@/stores/toastStore";

/** What the buttons of a finished export do: Explorer at the file, or the file in its default app. */
export type ExportedFileAction = "reveal" | "open";

/** A frame exported as an image opens in the image viewer; videos and audio play. */
export function isImagePath(path: string): boolean {
  return /\.(png|jpe?g)$/i.test(path);
}

/** The label of the open button: *Open* for an image, *Play* for a video or audio file. */
export function openLabel(path: string): string {
  return isImagePath(path) ? t.export.fileActions.open : t.export.fileActions.play;
}

/**
 * The toast for a failed reveal or open: the file is gone (moved or deleted since), the shell
 * could not do it, or anything else in the generic wording.
 */
export function exportedFileErrorToast(error: unknown, path: string, action: ExportedFileAction): ToastInput {
  const texts = t.export.fileActions;
  if (isIpcError(error) && error.kind === "fileNotFound") {
    return { tone: "error", text: texts.missing(baseName(path)) };
  }
  if (isIpcError(error) && error.kind === "unavailable") {
    return { tone: "error", text: action === "reveal" ? texts.revealUnavailable : texts.openUnavailable };
  }
  return errorToast(error, action === "reveal" ? texts.revealFailed : texts.openFailed);
}

/** *Show in folder* / *Play* / *Open* on the done toast and card; a failure becomes a toast. */
export async function runExportedFileAction(path: string, action: ExportedFileAction): Promise<void> {
  try {
    await (action === "reveal" ? commands.revealExportedFile(path) : commands.openExportedFile(path));
  } catch (error) {
    logError(error);
    showToast(exportedFileErrorToast(error, path, action));
  }
}
