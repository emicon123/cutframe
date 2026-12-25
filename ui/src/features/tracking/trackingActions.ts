/**
 * The edits on tracked objects (task 0766, design `region-tracking.md` §2.2): each one command and
 * one undo step in Rust; a failure becomes a toast.
 */
import { type ClipId, commands, type EffectInstanceRef, type TrackedRegionId } from "@/bindings";
import { useFaceBlurStore } from "@/features/effects/faceBlur";
import { t } from "@/i18n";
import { errorToast, logError } from "@/ipc/errors";
import { run } from "@/stores/appStore";
import { playheadStore } from "@/stores/playheadStore";
import { showToast } from "@/stores/toastStore";

async function attempt(command: Promise<unknown>, title: string): Promise<boolean> {
  try {
    await command;
    return true;
  } catch (error) {
    logError(error);
    showToast(errorToast(error, title));
    return false;
  }
}

/** `name` empty or blank restores the default name; an unchanged name sends nothing. */
export function renameTrackedObject(region: TrackedRegionId, name: string, before: string | null): void {
  if (name.trim() === (before ?? "").trim()) return;
  void run(commands.renameTrackedRegion(region, name.trim()));
}

export function removeTrackedObject(region: TrackedRegionId): void {
  void run(commands.removeTrackedRegion(region));
}

/**
 * A `privacy-blur` following the region, with the face blur row's Blur / Mosaic and strength.
 * `defaultStrength` stands in for an untouched slider: the command takes a number, never `null`.
 */
export function blurTrackedObject(clip: ClipId, region: TrackedRegionId, defaultStrength: number): void {
  void blurRegions(clip, [region], defaultStrength, t.inspector.tracking.blurFailed);
}

/** One blur per region (at most `MAX_BLURRED_REGIONS`), one undo step; whether it worked. */
export function blurRegions(
  clip: ClipId,
  regions: readonly TrackedRegionId[],
  defaultStrength: number,
  failed: string,
): Promise<boolean> {
  const { mode, strength } = useFaceBlurStore.getState();
  return attempt(
    commands.blurTrackedRegions({
      clip,
      regions: [...regions],
      mode,
      strength: strength ?? defaultStrength,
    }),
    failed,
  );
}

/** Keys `follower`'s position to the region as `source` shows it, anchored at the playhead. */
export function followTrackedObject(follower: ClipId, source: ClipId, region: TrackedRegionId): void {
  const at = playheadStore.getState().time;
  void attempt(
    commands.followTrackedRegion({ follower, source, region, at }),
    t.inspector.tracking.followFailed,
  );
}

/** Keys an effect's point (and size for a blur or mask) to a region of its clip. */
export function attachTrackedObject(instance: EffectInstanceRef, region: TrackedRegionId): void {
  void attempt(commands.attachTrackedRegion({ instance, region }), t.inspector.tracking.followFailed);
}
