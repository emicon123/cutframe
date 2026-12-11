/**
 * The inline title editor (F2.02, F2.03; design `text.md` §2, effects.md §4.7): a `<textarea>`
 * docked directly below the native preview, because nothing in the DOM may draw over it. The
 * preview slot shrinks while the dock is open (its `ResizeObserver` reports the new rectangle).
 *
 * Typing is one `setText` gesture: the preview shows each update live. Blur and Ctrl+Enter commit
 * (one `setText` entry), Escape cancels and restores the text, Enter inserts a line break. Being
 * a real text field, IME input works and the global shortcuts are off while it has focus.
 *
 * The toolbar above the field formats the selected text (F2.14, design `text-advanced.md` §2):
 * B / I / U, a colour, A− / A+ and Clear formatting, plus Ctrl+B / I / U in the field. A button
 * first commits the open `setText` gesture, then sends one `setTextSpanStyle` commit with the
 * selection as UTF-8 byte offsets (`richText.ts`); the colour picker is a gesture.
 */
import { type FocusEvent, type KeyboardEvent, useEffect, useRef, useState } from "react";
import { useStore } from "zustand";

import type { ClipId, TextSpan, TextStyle, TrackView_Serialize } from "@/bindings";
import { Button } from "@/components/ui/button";
import { bindingLabel } from "@/features/editor/actions";
import { t } from "@/i18n";
import { useProjectStore } from "@/stores/projectStore";

import { FormatToolbar } from "./FormatToolbar";
import { closeTextEditor, textEditStore } from "./textEditStore";
import { useTextEditor } from "./useTextEditor";

type TextOf = { content: string; style: TextStyle; spans: readonly TextSpan[] };

const NO_SPANS: readonly TextSpan[] = [];

function textOf(track: TrackView_Serialize | undefined, clip: ClipId): TextOf | null {
  const source = track?.clips.find((c) => c.id === clip)?.source;
  return source?.kind === "text"
    ? { content: source.content, style: source.style, spans: source.spans ?? NO_SPANS }
    : null;
}

export function TextEditDock() {
  const clip = useStore(textEditStore, (s) => s.clip);
  const selectAll = useStore(textEditStore, (s) => s.selectAll);
  // The track is a stable reference between unrelated project changes.
  const track = useProjectStore((s) =>
    clip ? s.state?.project.tracks.find((tr) => tr.clips.some((c) => c.id === clip)) : undefined,
  );
  if (!clip) return null;
  const text = textOf(track, clip);
  // A title that is not (yet) in the model: added a moment ago, or deleted. Nothing to edit.
  if (text === null || !track) return null;
  return <DockEditor key={clip} clip={clip} text={text} locked={track.locked} selectAll={selectAll} />;
}

/** The field's selection in UTF-16 offsets (the DOM's), for the toolbar. */
type Selection = { start: number; end: number };

/** Ctrl+B / I / U in the field (the global shortcuts are off while it has focus). */
const SHORTCUT_KEYS: Readonly<Record<string, "bold" | "italic" | "underline">> = {
  b: "bold",
  i: "italic",
  u: "underline",
};

function DockEditor({
  clip,
  text,
  locked,
  selectAll,
}: {
  clip: ClipId;
  text: TextOf;
  locked: boolean;
  selectAll: boolean;
}) {
  const editor = useTextEditor(clip, text.content);
  // Escape and Ctrl+Enter close the dock themselves; the blur that follows must not commit again.
  const closing = useRef(false);
  const field = useRef<HTMLTextAreaElement>(null);
  const dock = useRef<HTMLDivElement>(null);
  const [selection, setSelection] = useState<Selection>({ start: 0, end: 0 });
  const readSelection = () => {
    const element = field.current;
    if (element) setSelection({ start: element.selectionStart, end: element.selectionEnd });
  };

  // Focus once when the dock opens: a new title's placeholder is selected, else the caret goes last.
  useEffect(() => {
    const element = field.current;
    if (!element) return;
    element.focus();
    if (selectAll) element.select();
    else element.setSelectionRange(element.value.length, element.value.length);
    setSelection({ start: element.selectionStart, end: element.selectionEnd });
  }, [selectAll]);

  /** Commits the typed text first: formatting a gesture's base would lose it (design §2). */
  const commitText = () => editor.commit();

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
    } else if ((event.ctrlKey || event.metaKey) && !event.altKey && !event.shiftKey) {
      const key = SHORTCUT_KEYS[event.key.toLowerCase()];
      if (key) {
        event.preventDefault();
        toolbar.current?.(key);
      }
    }
  };

  const toolbar = useRef<((key: "bold" | "italic" | "underline") => void) | null>(null);

  /** Focus leaving the field (or the colour picker) for something outside the dock closes it. */
  const leaves = (event: FocusEvent) => !dock.current?.contains(event.relatedTarget);

  const onBlur = (event: FocusEvent<HTMLTextAreaElement>) => {
    if (closing.current) return;
    void editor.commit();
    // Switching to another app keeps the dock open; clicking elsewhere in the editor closes it,
    // the toolbar's colour picker does not.
    if (leaves(event) && document.hasFocus()) closeTextEditor();
  };

  return (
    <div
      role="group"
      aria-label={t.text.editor}
      className="flex shrink-0 items-start gap-2 border-t bg-panel p-2"
      data-testid="text-edit-dock"
      ref={dock}
    >
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <FormatToolbar
          clip={clip}
          content={editor.value}
          style={text.style}
          spans={text.spans}
          selection={selection}
          disabled={locked}
          commitText={commitText}
          shortcutsRef={toolbar}
          onLeave={(event) => {
            if (!closing.current && leaves(event) && document.hasFocus()) closeTextEditor();
          }}
        />
        <textarea
          aria-label={t.text.editor}
          data-testid="text-edit-dock-input"
          rows={3}
          value={editor.value}
          disabled={locked}
          spellCheck
          className="min-h-16 w-full resize-none rounded-md border border-input bg-background px-2 py-1.5 text-sm outline-none focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 disabled:opacity-50"
          ref={field}
          onChange={editor.onChange}
          onCompositionStart={editor.onCompositionStart}
          onCompositionEnd={editor.onCompositionEnd}
          onKeyDown={onKeyDown}
          onBlur={onBlur}
          onSelect={readSelection}
        />
      </div>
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
