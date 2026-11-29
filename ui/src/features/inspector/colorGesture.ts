/**
 * The edit phases of a native colour input (`<input type="color">`, ADR-0006), kept apart from the
 * DOM so they can be tested:
 *
 * - `input` events while the picker is open are one gesture of `update`s (coalesced per animation
 *   frame by `beginGesture`); the gesture opens on the first one;
 * - the native `change` event (the picker closed on a new colour) commits it, or is a single
 *   `commit` when no gesture is open (it was cancelled by a window blur, or the value was typed);
 * - the input losing focus with the gesture still open (the picker closed on the colour it opened
 *   with, so no `change`) commits the last value, which records nothing when it is unchanged; an
 *   open gesture would otherwise block every other edit (`GestureInProgress`);
 * - unmount cancels.
 */
import { beginGesture, type Gesture, type GestureSender } from "@/ipc/gesture";

export type ColorGesture<V> = {
  input: (value: V, send: GestureSender<V>) => void;
  change: (value: V, send: GestureSender<V>) => void;
  blur: () => void;
  cancel: () => void;
};

export function createColorGesture<V>(): ColorGesture<V> {
  let drag: Gesture<V> | null = null;
  let last: { value: V } | null = null;

  const take = () => {
    const gesture = drag?.active ? drag : null;
    const value = last;
    drag = null;
    last = null;
    return { gesture, value };
  };

  return {
    input(value, send) {
      // A gesture cancelled meanwhile (Escape, window blur) gives way to a new one.
      if (!drag?.active) drag = beginGesture(send);
      last = { value };
      drag.update(value);
    },
    change(value, send) {
      const { gesture } = take();
      void (gesture ?? beginGesture(send)).commit(value);
    },
    blur() {
      const { gesture, value } = take();
      if (gesture && value) void gesture.commit(value.value);
    },
    cancel() {
      const { gesture } = take();
      if (gesture) void gesture.cancel();
    },
  };
}
