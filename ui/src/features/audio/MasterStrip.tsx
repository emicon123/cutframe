/**
 * The master strip at the right edge of the timeline (F2.81, F2.82): the stereo master meter and
 * the **Master** button that opens the master volume popover.
 */
import { commands } from "@/bindings";
import { t } from "@/i18n";
import { useProjectStore } from "@/stores/projectStore";

import { MasterMeter } from "./LevelMeters";
import { VolumePopover } from "./VolumePopover";

const sendMaster = (volume: number, phase: Parameters<typeof commands.setMasterVolume>[1]) =>
  commands.setMasterVolume(volume, phase);

export function MasterStrip() {
  const volume = useProjectStore((s) => s.state?.project.masterVolume ?? 1);
  return (
    <div className="flex w-7 shrink-0 flex-col items-center border-l bg-panel" data-testid="master-strip">
      <MasterMeter />
      <VolumePopover
        value={volume}
        send={sendMaster}
        title={t.timeline.masterVolume}
        label={t.timeline.masterVolume}
        tip={t.timeline.masterTip}
        testId="master-volume"
        side="left"
        className="h-auto w-full rounded-none px-0 py-1 text-2xs [writing-mode:vertical-rl]"
      >
        {t.timeline.master}
      </VolumePopover>
    </div>
  );
}
