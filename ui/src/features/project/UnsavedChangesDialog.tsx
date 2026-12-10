import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { usePreviewOccluder } from "@/features/preview/occlusion";
import { t } from "@/i18n";
import { displayProjectName } from "@/lib/defaultNames";
import { useProjectStore } from "@/stores/projectStore";

import { answerUnsaved, useUnsavedPrompt } from "./unsavedPrompt";

/** Save / Don't save / Cancel, shown while `askUnsaved()` waits. Escape and ✕ mean Cancel. */
export function UnsavedChangesDialog() {
  const open = useUnsavedPrompt((s) => s.resolve !== null);
  const name = displayProjectName(useProjectStore((s) => s.state?.project.name ?? ""));
  usePreviewOccluder(open);

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) answerUnsaved("cancel");
      }}
    >
      <DialogContent className="sm:max-w-md" closeLabel={t.unsaved.cancel} data-testid="unsaved-dialog">
        <DialogHeader>
          <DialogTitle>{t.unsaved.title(name)}</DialogTitle>
          <DialogDescription>{t.unsaved.description}</DialogDescription>
        </DialogHeader>
        <DialogFooter>
          <Button variant="ghost" data-testid="unsaved-cancel" onClick={() => answerUnsaved("cancel")}>
            {t.unsaved.cancel}
          </Button>
          <Button variant="secondary" data-testid="unsaved-discard" onClick={() => answerUnsaved("discard")}>
            {t.unsaved.discard}
          </Button>
          <Button autoFocus data-testid="unsaved-save" onClick={() => answerUnsaved("save")}>
            {t.unsaved.save}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
