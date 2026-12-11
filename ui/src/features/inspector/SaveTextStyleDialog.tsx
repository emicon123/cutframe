/**
 * Inspector → Text → *Save style…* (F2.17, design `text-advanced.md` §2): names the selected
 * title's committed style and saves it as the user's own preset (`saveTextPreset`). Not an undo
 * step (app data). The style then shows under *My styles* in the Library's Text tab.
 */
import { useState } from "react";

import type { ClipId } from "@/bindings";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { usePreviewOccluder } from "@/features/preview/occlusion";
import { saveTextPreset } from "@/features/text/textPresetStore";
import { t } from "@/i18n";
import { showToast } from "@/stores/toastStore";

/** Rust's limit on a preset name (trimmed). */
export const MAX_STYLE_NAME = 64;

/** The trimmed name, or `null` when it is empty or too long. */
export function validStyleName(name: string): string | null {
  const trimmed = name.trim();
  // UTF-16 units: never more than Rust's character count, so a name the field allows is valid.
  return trimmed.length > 0 && trimmed.length <= MAX_STYLE_NAME ? trimmed : null;
}

export function SaveTextStyleButton({ clip }: { clip: ClipId }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button
        size="xs"
        variant="outline"
        className="self-start"
        data-testid="inspector-text-save-style"
        onClick={() => setOpen(true)}
      >
        {t.inspector.text.saveStyle}
      </Button>
      {open && <SaveTextStyleDialog clip={clip} onClose={() => setOpen(false)} />}
    </>
  );
}

function SaveTextStyleDialog({ clip, onClose }: { clip: ClipId; onClose: () => void }) {
  const ti = t.inspector.text;
  const [name, setName] = useState("");
  const [saving, setSaving] = useState(false);
  usePreviewOccluder(true);
  const valid = validStyleName(name);

  const submit = (event: { preventDefault: () => void }) => {
    event.preventDefault();
    if (valid === null || saving) return;
    setSaving(true);
    void saveTextPreset(clip, valid).then((ok) => {
      setSaving(false);
      if (!ok) return;
      showToast({ tone: "success", text: ti.styleSaved(valid) });
      onClose();
    });
  };

  return (
    <Dialog open onOpenChange={(next) => !next && onClose()}>
      <DialogContent className="sm:max-w-sm" closeLabel={ti.cancel}>
        <form onSubmit={submit} className="flex flex-col gap-4">
          <DialogHeader>
            <DialogTitle>{ti.saveStyleTitle}</DialogTitle>
            <DialogDescription>{ti.saveStyleDescription}</DialogDescription>
          </DialogHeader>
          <Input
            aria-label={ti.styleName}
            placeholder={ti.styleName}
            value={name}
            maxLength={MAX_STYLE_NAME}
            autoFocus
            data-testid="save-text-style-name"
            onChange={(event) => setName(event.target.value)}
          />
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose}>
              {ti.cancel}
            </Button>
            <Button type="submit" disabled={valid === null || saving} data-testid="save-text-style-confirm">
              {ti.save}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
