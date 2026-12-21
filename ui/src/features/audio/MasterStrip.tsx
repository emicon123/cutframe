/**
 * The master strip at the right edge of the timeline (F2.81, F2.82): the stereo master meter with
 * the limiter's gain reduction and the **Master** button that opens the master volume popover,
 * whose footer holds the limiter switch (design `audio-polish.md` §6.1).
 */
import { useId } from "react";

import { commands } from "@/bindings";
import { t } from "@/i18n";
import { run } from "@/stores/appStore";
import { useProjectStore } from "@/stores/projectStore";

import { MasterMeter } from "./LevelMeters";
import { VolumePopover } from "./VolumePopover";

const sendMaster = (volume: number, phase: Parameters<typeof commands.setMasterVolume>[1]) =>
  commands.setMasterVolume(volume, phase);

/** The master limiter on/off switch: one undoable `setMasterLimiter` per change. */
export function LimiterSwitch() {
  const enabled = useProjectStore((s) => s.state?.project.masterLimiter ?? true);
  const id = useId();
  return (
    <label htmlFor={id} className="flex items-center gap-2 text-sm" title={t.timeline.limiterTip}>
      <input
        id={id}
        type="checkbox"
        className="size-4 accent-primary focus-visible:outline-2 focus-visible:outline-ring"
        checked={enabled}
        data-testid="master-limiter"
        onChange={(event) => void run(commands.setMasterLimiter(event.target.checked))}
      />
      {t.timeline.limiter}
    </label>
  );
}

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
        footer={<LimiterSwitch />}
        className="h-auto w-full rounded-none px-0 py-1 text-2xs [writing-mode:vertical-rl]"
      >
        {t.timeline.master}
      </VolumePopover>
    </div>
  );
}
