/**
 * The edit phases of typing a title (design `text.md` §2, ADR-0006), kept apart from the DOM so
 * they can be tested: one `setText` gesture per editing session.
 *
 * - every input sends `update` (coalesced to one per animation frame by `beginGesture`); the
 *   gesture opens on the first one, so focusing and leaving without typing sends nothing;
 * - while an IME composes, nothing is sent: the composed text goes out on `compositionEnd`;
 * - `commit` (blur, Ctrl+Enter) records the last text as one history entry;
 * - `cancel` (Escape) restores the text the gesture started from.
 */
import { MAX_TEXT_LEN } from "@/bindings";
import { beginGesture, type Gesture, type GestureSender } from "@/ipc/gesture";

const encoder = new TextEncoder();

/**
 * `text` cut to at most `maxBytes` UTF-8 bytes (Rust's `MAX_TEXT_LEN` counts bytes), never inside
 * a character.
 */
export function clampTextLength(text: string, maxBytes: number = MAX_TEXT_LEN): string {
  if (text.length <= maxBytes / 3 || encoder.encode(text).length <= maxBytes) return text;
  let bytes = 0;
  let end = 0;
  for (const char of text) {
    const size = encoder.encode(char).length;
    if (bytes + size > maxBytes) break;
    bytes += size;
    end += char.length;
  }
  return text.slice(0, end);
}

/** The first non-empty line of a title, trimmed (its label on the timeline). */
export function firstLine(content: string): string {
  return (
    content
      .split("\n")
      .map((line) => line.trim())
      .find((line) => line !== "") ?? ""
  );
}

export type TextGesture = {
  /** The text changed (an `input` event). `composing`: an IME composition is in progress. */
  input: (value: string, composing: boolean) => void;
  /** The IME composition ended with the field holding `value`. */
  compositionEnd: (value: string) => void;
  /** Records the last text. Resolves `false` when nothing was typed or the commit failed. */
  commit: () => Promise<boolean>;
  /** Restores the text from before the gesture. */
  cancel: () => Promise<void>;
  readonly active: boolean;
};

export function createTextGesture(send: GestureSender<string>): TextGesture {
  let gesture: Gesture<string> | null = null;
  let last: string | null = null;

  const take = () => {
    const open = gesture?.active ? gesture : null;
    const value = last;
    gesture = null;
    last = null;
    return { open, value };
  };

  const input = (value: string, composing: boolean) => {
    if (composing) return;
    // A gesture cancelled meanwhile (another gesture began) gives way to a new one.
    if (!gesture?.active) gesture = beginGesture(send);
    last = value;
    gesture.update(value);
  };

  return {
    get active() {
      return gesture?.active ?? false;
    },
    input,
    compositionEnd: (value) => input(value, false),
    commit() {
      const { open, value } = take();
      return open && value !== null ? open.commit(value) : Promise.resolve(false);
    },
    cancel() {
      const { open } = take();
      return open ? open.cancel() : Promise.resolve();
    },
  };
}
