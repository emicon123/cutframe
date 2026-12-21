/**
 * Level meters (F2.82, design `audio-basics.md` §6.3): the last `audio-levels` per track and for
 * the master, in dB with a 1 s peak hold, a 24 dB/s fall-off and a clip latch, plus the master
 * limiter's gain reduction (`audio-polish.md` §6.1) held and released the same way. The math is pure;
 * the store runs one animation-frame loop while something is lit and hands each meter its state
 * through a subscription, so meters update the DOM directly and nothing re-renders per frame.
 */
import { type AudioLevels, events, type TrackId } from "@/bindings";
import { useAppStore } from "@/stores/appStore";

/** The bottom of the scale: quieter is drawn as silence. */
export const FLOOR_DB = -60;
/** How long the peak mark stays before it falls. */
export const HOLD_MS = 1000;
/** How fast bars (and released peak marks) fall. */
export const FALL_DB_PER_SECOND = 24;
/** The marks of the master meter's scale. */
export const METER_TICKS_DB = [0, -6, -12, -24, -48] as const;

/** One meter channel. `level` and `hold` are dB (`FLOOR_DB` = silent). */
export type MeterChannel = {
  level: number;
  hold: number;
  /** When `hold` was last raised (ms, the caller's clock). */
  holdAt: number;
  /** A peak above full scale (linear > 1) arrived; stays until `clearClip`. */
  clipped: boolean;
};

export const SILENT: MeterChannel = { level: FLOOR_DB, hold: FLOOR_DB, holdAt: 0, clipped: false };

/** `20·log10(peak)`, never below `FLOOR_DB` (also for 0, negative or missing values). */
export function linearToDb(peak: number | null | undefined): number {
  if (peak == null || !(peak > 0)) return FLOOR_DB;
  return Math.max(FLOOR_DB, 20 * Math.log10(peak));
}

/** Where `db` sits on a meter, 0 (floor) ..= 1 (0 dBFS and above). */
export function meterFraction(db: number): number {
  return Math.min(1, Math.max(0, (db - FLOOR_DB) / -FLOOR_DB));
}

/** The channel after a new peak (linear) at `now`: the bar jumps up, the hold mark follows. */
export function feedChannel(
  channel: MeterChannel,
  peak: number | null | undefined,
  now: number,
): MeterChannel {
  const db = linearToDb(peak);
  const raise = db >= channel.hold;
  return {
    level: Math.max(channel.level, db),
    hold: raise ? db : channel.hold,
    holdAt: raise ? now : channel.holdAt,
    clipped: channel.clipped || (peak ?? 0) > 1,
  };
}

/**
 * The channel `dt` ms later at `now`: the bar falls at `FALL_DB_PER_SECOND`, the hold mark too
 * once it is older than `HOLD_MS`, never below the bar.
 */
export function decayChannel(channel: MeterChannel, now: number, dt: number): MeterChannel {
  const fall = (FALL_DB_PER_SECOND * Math.max(0, dt)) / 1000;
  const level = Math.max(FLOOR_DB, channel.level - fall);
  const held = now - channel.holdAt < HOLD_MS;
  const hold = Math.max(level, held ? channel.hold : channel.hold - fall);
  return { ...channel, level, hold };
}

/** Whether the channel still draws something besides a clip light. */
export const isLit = (channel: MeterChannel): boolean => channel.level > FLOOR_DB || channel.hold > FLOOR_DB;

/** The bottom of the limiter's gain-reduction scale (design `audio-polish.md` §6.1), dB. */
export const REDUCTION_RANGE_DB = 12;

/** The master limiter's gain reduction as the meter shows it: dB >= 0, held like a peak. */
export type ReductionMeter = {
  /** dB of gain reduction, 0 = none. */
  db: number;
  /** When `db` was last raised (ms, the caller's clock). */
  heldAt: number;
};

export const NO_REDUCTION: ReductionMeter = { db: 0, heldAt: 0 };

/** The reduction after a new reading (dB, >= 0) at `now`: it jumps up and is held from there. */
export function feedReduction(
  meter: ReductionMeter,
  db: number | null | undefined,
  now: number,
): ReductionMeter {
  const value = db != null && db > 0 ? db : 0;
  return value >= meter.db && value > 0 ? { db: value, heldAt: now } : meter;
}

/** The reduction `dt` ms later at `now`: held for `HOLD_MS`, then falls at `FALL_DB_PER_SECOND`. */
export function decayReduction(meter: ReductionMeter, now: number, dt: number): ReductionMeter {
  if (meter.db <= 0 || now - meter.heldAt < HOLD_MS) return meter;
  return { ...meter, db: Math.max(0, meter.db - (FALL_DB_PER_SECOND * Math.max(0, dt)) / 1000) };
}

/** Where a reduction sits on its bar, 0 (none) ..= 1 (`REDUCTION_RANGE_DB` or more). */
export function reductionFraction(db: number): number {
  return Math.min(1, Math.max(0, db / REDUCTION_RANGE_DB));
}

/** Meter keys: a track's id, or the master's two channels. */
export const MASTER_LEFT = "master:left";
export const MASTER_RIGHT = "master:right";
export const trackMeterKey = (track: TrackId): string => `track:${track}`;
/** The Voiceover panel's input meter (`recorder-status`). */
export const RECORDER_INPUT = "recorder:input";

type Listener = (channel: MeterChannel) => void;

/** The meters of the app: channels by key, subscribers, and the fall-off loop. */
export function createMeters(frame: {
  request: (callback: (now: number) => void) => number;
  cancel: (id: number) => void;
}) {
  const channels = new Map<string, MeterChannel>();
  const listeners = new Map<string, Set<Listener>>();
  let reduction = NO_REDUCTION;
  const reductionListeners = new Set<(meter: ReductionMeter) => void>();
  const notifyReduction = () => {
    for (const listener of reductionListeners) listener(reduction);
  };
  let loop = 0;
  let last = 0;

  const notify = (key: string) => {
    const channel = channels.get(key) ?? SILENT;
    for (const listener of listeners.get(key) ?? []) listener(channel);
  };

  const tick = (now: number) => {
    loop = 0;
    const dt = now - last;
    last = now;
    let lit = false;
    for (const [key, channel] of channels) {
      const next = decayChannel(channel, now, dt);
      channels.set(key, next);
      lit ||= isLit(next);
      notify(key);
    }
    const nextReduction = decayReduction(reduction, now, dt);
    if (nextReduction !== reduction) {
      reduction = nextReduction;
      notifyReduction();
    }
    lit ||= reduction.db > 0;
    if (lit) loop = frame.request(tick);
  };

  const ensureLoop = (now: number) => {
    if (loop !== 0) return;
    last = now;
    loop = frame.request(tick);
  };

  return {
    /** Takes one `audio-levels` event that arrived at `now`. */
    apply(levels: AudioLevels, now: number): void {
      const feed = (key: string, peak: number | null | undefined) =>
        channels.set(key, feedChannel(channels.get(key) ?? SILENT, peak, now));
      feed(MASTER_LEFT, levels.master.left);
      feed(MASTER_RIGHT, levels.master.right);
      for (const level of levels.tracks) feed(trackMeterKey(level.track), level.peak);
      for (const key of channels.keys()) notify(key);
      const nextReduction = feedReduction(reduction, levels.reduction, now);
      if (nextReduction !== reduction) {
        reduction = nextReduction;
        notifyReduction();
      }
      ensureLoop(now);
    },
    /** Takes one peak (linear) of a single channel, e.g. the recorder input. */
    feed(key: string, peak: number | null | undefined, now: number): void {
      channels.set(key, feedChannel(channels.get(key) ?? SILENT, peak, now));
      notify(key);
      ensureLoop(now);
    },
    /** Turns a clip light off (a click on it). */
    clearClip(keys: readonly string[]): void {
      for (const key of keys) {
        const channel = channels.get(key);
        if (channel?.clipped) {
          channels.set(key, { ...channel, clipped: false });
          notify(key);
        }
      }
    },
    get(key: string): MeterChannel {
      return channels.get(key) ?? SILENT;
    },
    /** Calls `listener` with the channel now and on every change; returns the unsubscribe. */
    subscribe(key: string, listener: Listener): () => void {
      let set = listeners.get(key);
      if (!set) listeners.set(key, (set = new Set()));
      set.add(listener);
      listener(channels.get(key) ?? SILENT);
      return () => {
        set.delete(listener);
        if (set.size === 0) listeners.delete(key);
      };
    },
    /** The master limiter's reduction now. */
    reduction(): ReductionMeter {
      return reduction;
    },
    /** Calls `listener` with the limiter's reduction now and on every change; returns the unsubscribe. */
    subscribeReduction(listener: (meter: ReductionMeter) => void): () => void {
      reductionListeners.add(listener);
      listener(reduction);
      return () => {
        reductionListeners.delete(listener);
      };
    },
    /** Drops every channel (a closed project). */
    reset(): void {
      channels.clear();
      reduction = NO_REDUCTION;
      notifyReduction();
      if (loop !== 0) frame.cancel(loop);
      loop = 0;
      for (const key of listeners.keys()) notify(key);
    },
  };
}

export type Meters = ReturnType<typeof createMeters>;

export const meters: Meters = createMeters({
  request: (callback) => requestAnimationFrame(callback),
  cancel: (id) => cancelAnimationFrame(id),
});

/** Feeds `audio-levels` into `meters`. Returns a cleanup function. */
export function startMeterSync(): () => void {
  const subscription = events.audioLevels.listen((event) => meters.apply(event.payload, performance.now()));
  subscription.catch(useAppStore.getState().reportError);
  return () => {
    void subscription.then((stop) => stop()).catch(() => undefined);
    meters.reset();
  };
}
