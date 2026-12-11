/**
 * Inspector → Text (F2.02, F2.03): the content of one title, bound to the same `setText` gesture
 * as the docked editor below the preview (`useTextEditor`). Blur and Ctrl+Enter commit, Escape
 * cancels, Enter inserts a line break. *Save style…* keeps the title's style as the user's own
 * preset (F2.17).
 */
import type { KeyboardEvent } from "react";

import { useTextEditor } from "@/features/text/useTextEditor";
import { t } from "@/i18n";

import { SaveTextStyleButton } from "./SaveTextStyleDialog";
import { anyLocked, type SectionProps } from "./sections";

export function TextSection({ targets }: SectionProps) {
  const [item] = targets;
  if (item?.clip.source.kind !== "text") return null;
  const disabled = anyLocked(targets);
  return (
    <>
      <ContentField clip={item.clip.id} content={item.clip.source.content} disabled={disabled} />
      <SaveTextStyleButton clip={item.clip.id} />
    </>
  );
}

function ContentField({ clip, content, disabled }: { clip: string; content: string; disabled: boolean }) {
  const editor = useTextEditor(clip, content);

  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (editor.composing() || event.nativeEvent.isComposing) return;
    if (event.key === "Escape") {
      event.preventDefault();
      void editor.cancel();
      event.currentTarget.blur();
    } else if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      event.currentTarget.blur();
    }
  };

  return (
    <textarea
      aria-label={t.inspector.text.content}
      data-testid="inspector-text-content"
      rows={4}
      value={editor.value}
      disabled={disabled}
      spellCheck
      className="min-h-20 w-full resize-y rounded-md border border-input bg-background px-2 py-1.5 text-sm outline-none focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 disabled:opacity-50"
      onChange={editor.onChange}
      onCompositionStart={editor.onCompositionStart}
      onCompositionEnd={editor.onCompositionEnd}
      onKeyDown={onKeyDown}
      // After Escape the gesture is already cancelled, so this commit sends nothing.
      onBlur={() => void editor.commit()}
    />
  );
}
