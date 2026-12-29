/**
 * The question before the first download of a cutout model (task 0930, design `local-cutout.md` §7):
 * how much, from where, and how long the work takes. A no leaves the effect on; the whole picture
 * shows until the cutout is prepared.
 */
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useExportStore } from "@/features/export/exportStore";
import { formatBytes } from "@/features/preferences/preferences";
import { usePreviewOccluder } from "@/features/preview/occlusion";
import { t } from "@/i18n";

import { answerCutoutConsent } from "./cutoutActions";
import { useCutoutStore } from "./cutoutStore";

const tc = t.inspector.cutout;

/**
 * `App` mounts one, and the export dialog one inside itself (`inExport`): a click in a dialog that is
 * not part of its tree would close the export dialog. Only one of them shows.
 */
export function CutoutConsentDialog({ inExport = false }: { inExport?: boolean }) {
  const here = useExportStore((s) => s.dialogOpen) === inExport;
  const consent = useCutoutStore((s) => (here ? s.consent : null));
  usePreviewOccluder(consent !== null);
  return (
    <Dialog open={consent !== null} onOpenChange={(open) => !open && void answerCutoutConsent(false)}>
      {consent && (
        <DialogContent data-testid="cutout-consent">
          <DialogHeader>
            <DialogTitle>{tc.consentTitle}</DialogTitle>
            <DialogDescription>{tc.consent(formatBytes(consent.bytes))}</DialogDescription>
          </DialogHeader>
          <p className="text-sm">{tc.duration}</p>
          <DialogFooter>
            <Button
              variant="ghost"
              data-testid="cutout-consent-cancel"
              onClick={() => void answerCutoutConsent(false)}
            >
              {tc.notNow}
            </Button>
            <Button data-testid="cutout-consent-start" onClick={() => void answerCutoutConsent(true)}>
              {tc.download}
            </Button>
          </DialogFooter>
        </DialogContent>
      )}
    </Dialog>
  );
}
