/**
 * The inline title editor (F2.02, F2.03; design `text.md` §2, effects.md §4.7): a `<textarea>`
 * docked directly below the native preview, because nothing in the DOM may draw over it. The
 * preview slot shrinks while the dock is open (its `ResizeObserver` reports the new rectangle).
 *
 * Typing is one `setText` gesture: the preview shows each update live. Blur and Ctrl+Enter commit
 * (one `setText` entry), Escape cancels and restores the text, Enter inserts a line break. Being
 * a real text field, IME input works and the global shortcuts are off while it has focus.
 */
import { type KeyboardEvent, useEffect, useRef } from "react";
import { useStore } from "zustand";

import type { ClipId, TrackView_Serialize } from "@/bindings";
import { Button } from "@/components/ui/button";
import { bindingLabel } from "@/features/editor/actions";
import { t } from "@/i18n";
import { useProjectStore } from "@/stores/projectStore";

import { closeTextEditor, textEditStore } from "./textEditStore";
import { useTextEditor } from "./useTextEditor";

function textOf(track: TrackView_Serialize | undefined, clip: ClipId): string | null {
  const source = track?.clips.find((c) => c.id === clip)?.source;
  return source?.kind === "text" ? source.content : null;
}

export function TextEditDock() {
  const clip = useStore(textEditStore, (s) => s.clip);
  const selectAll = useStore(textEditStore, (s) => s.selectAll);
  // The track is a stable reference between unrelated project changes.
  const track = useProjectStore((s) =>
    clip ? s.state?.project.tracks.find((tr) => tr.clips.some((c) => c.id === clip)) : undefined,
  );
  if (!clip) return null;
  const content = textOf(track, clip);
  // A title that is not (yet) in the model: added a moment ago, or deleted. Nothing to edit.
  if (content === null || !track) return null;
  return <DockEditor key={clip} clip={clip} content={content} locked={track.locked} selectAll={selectAll} />;
}

function DockEditor({
  clip,
  content,
  locked,
  selectAll,
}: {
  clip: ClipId;
  content: string;
  locked: boolean;
  selectAll: boolean;
}) {
  const editor = useTextEditor(clip, content);
  // Escape and Ctrl+Enter close the dock themselves; the blur that follows must not commit again.
  const closing = useRef(false);
  const field = useRef<HTMLTextAreaElement>(null);

  // Focus once when the dock opens: a new title's placeholder is selected, else the caret goes last.
  useEffect(() => {
    const element = field.current;
    if (!element) return;
    element.focus();
    if (selectAll) element.select();
    else element.setSelectionRange(element.value.length, element.value.length);
  }, [selectAll]);

  const finish = () => {
    closing.current = true;
    void editor.commit();
    closeTextEditor();
  };

  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (editor.composing() || event.nativeEvent.isComposing) return;
    if (event.key === "Escape") {
      event.preventDefault();
      closing.current = true;
      void editor.cancel();
      closeTextEditor();
    } else if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      finish();
    }
  };

  const onBlur = () => {
    if (closing.current) return;
    void editor.commit();
    // Switching to another app keeps the dock open; clicking elsewhere in the editor closes it.
    if (document.hasFocus()) closeTextEditor();
  };

  return (
    <div
      role="group"
      aria-label={t.text.editor}
      className="flex shrink-0 items-start gap-2 border-t bg-panel p-2"
      data-testid="text-edit-dock"
    >
      <textarea
        aria-label={t.text.editor}
        data-testid="text-edit-dock-input"
        rows={3}
        value={editor.value}
        disabled={locked}
        spellCheck
        className="min-h-16 flex-1 resize-none rounded-md border border-input bg-background px-2 py-1.5 text-sm outline-none focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 disabled:opacity-50"
        ref={field}
        onChange={editor.onChange}
        onCompositionStart={editor.onCompositionStart}
        onCompositionEnd={editor.onCompositionEnd}
        onKeyDown={onKeyDown}
        onBlur={onBlur}
      />
      <div className="flex flex-col items-end gap-1.5">
        <Button
          size="xs"
          variant="secondary"
          // Keep the focus in the field, so its blur does not race the click.
          onMouseDown={(event) => event.preventDefault()}
          onClick={finish}
        >
          {t.text.done}
        </Button>
        <span className="max-w-40 text-right text-xs text-muted-foreground">
          {t.text.editorHint(bindingLabel({ key: "Enter", mod: true }))}
        </span>
      </div>
    </div>
  );
}
