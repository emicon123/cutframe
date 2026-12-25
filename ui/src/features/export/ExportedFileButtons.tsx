import { FolderOpen, Play } from "lucide-react";

import { Button } from "@/components/ui/button";
import { t } from "@/i18n";

import { isImagePath, openLabel, runExportedFileAction } from "./exportedFile";

/** *Show in folder* and *Play* (or *Open* for an image) for a file an export wrote (F1.98). */
export function ExportedFileButtons({ path, revealOnly = false }: { path: string; revealOnly?: boolean }) {
  return (
    <div className="flex gap-1.5">
      <Button
        variant="outline"
        size="xs"
        data-testid="reveal-exported-file"
        onClick={() => void runExportedFileAction(path, "reveal")}
      >
        <FolderOpen aria-hidden />
        {t.export.fileActions.reveal}
      </Button>
      {!revealOnly && (
        <Button variant="outline" size="xs" onClick={() => void runExportedFileAction(path, "open")}>
          {!isImagePath(path) && <Play aria-hidden />}
          {openLabel(path)}
        </Button>
      )}
    </div>
  );
}
