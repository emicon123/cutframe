import { Button } from "@/components/ui/button";
import { t } from "@/i18n";
import { formatFrameRate } from "@/lib/time";

import { type FrameRateChoice, takeFootageRate } from "./frameRateNotice";

/** *Use 25 fps* and *Keep 30 fps* on the notice about footage of another rate (F0.18a). */
export function FrameRateButtons({ choice, onDone }: { choice: FrameRateChoice; onDone: () => void }) {
  return (
    <div className="flex flex-wrap gap-1.5">
      <Button
        variant="outline"
        size="xs"
        data-testid="frame-rate-use"
        onClick={() => {
          onDone();
          void takeFootageRate(choice);
        }}
      >
        {t.frameRate.use(formatFrameRate(choice.footage))}
      </Button>
      <Button variant="ghost" size="xs" data-testid="frame-rate-keep" onClick={onDone}>
        {t.frameRate.keep(formatFrameRate(choice.current))}
      </Button>
    </div>
  );
}
