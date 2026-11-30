/**
 * A text field bound to one title's content (design `text.md` §2), shared by the docked editor
 * and the inspector's Text section. Typing is one `setText` gesture (`textGesture.ts`); the field
 * shows what the user typed while the gesture is open (the native preview shows Rust's live
 * result), and the model's content otherwise, so undo and edits elsewhere show up in it.
 */
import { type ChangeEvent, type CompositionEvent, useEffect, useRef, useState } from "react";

import { type ClipId, commands } from "@/bindings";

import { clampTextLength, createTextGesture } from "./textGesture";

export type TextEditor = {
  value: string;
  onChange: (event: ChangeEvent<HTMLTextAreaElement>) => void;
  onCompositionStart: () => void;
  onCompositionEnd: (event: CompositionEvent<HTMLTextAreaElement>) => void;
  /** Whether an IME composition is in progress (Enter and Escape belong to the IME then). */
  composing: () => boolean;
  /** Records the typed text (one `setText` entry). */
  commit: () => Promise<boolean>;
  /** Drops the typed text; the title returns to the content before the gesture. */
  cancel: () => Promise<void>;
};

/** Mount it per clip (`key={clip}`): the gesture is bound to the clip it was created for. */
export function useTextEditor(clip: ClipId, content: string): TextEditor {
  const [draft, setDraft] = useState<string | null>(null);
  const [gesture] = useState(() => createTextGesture((value, phase) => commands.setText(clip, value, phase)));
  const composing = useRef(false);
  // Bumped by every edit, so a commit that resolves after new typing keeps the new draft.
  const generation = useRef(0);
  // Text still being typed when the field goes away (selection changed, dock closed) is kept.
  useEffect(() => () => void gesture.commit(), [gesture]);

  return {
    value: draft ?? content,
    onChange(event) {
      const next = clampTextLength(event.target.value);
      generation.current += 1;
      setDraft(next);
      gesture.input(next, composing.current);
    },
    onCompositionStart() {
      composing.current = true;
    },
    onCompositionEnd(event) {
      composing.current = false;
      gesture.compositionEnd(clampTextLength(event.currentTarget.value));
    },
    composing: () => composing.current,
    commit() {
      const at = generation.current;
      return gesture.commit().then((ok) => {
        if (generation.current === at) setDraft(null);
        return ok;
      });
    },
    cancel() {
      generation.current += 1;
      setDraft(null);
      return gesture.cancel();
    },
  };
}
