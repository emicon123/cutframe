import { ChevronDown, Copy, TriangleAlert } from "lucide-react";
import { type ReactNode, useEffect, useId, useRef, useState } from "react";

import { commands, type MetadataPatch_Deserialize as MetadataPatch, type MetadataView } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { showToast } from "@/stores/toastStore";
import { t } from "@/i18n";
import { logError } from "@/ipc/errors";
import { cn } from "@/lib/utils";
import { run } from "@/stores/appStore";

import { Field } from "./Field";
import { chaptersText, hashtagsText, parseChapters, parseHashtags } from "./detailsText";

/** YouTube's limits, which Rust enforces (`app_core::metadata`). */
const MAX_TITLE = 100;
const MAX_DESCRIPTION = 5000;

const TEXTAREA =
  "w-full resize-y rounded-md border border-input bg-background px-2 py-1.5 text-sm outline-none focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 aria-invalid:border-destructive";

/** The values of a field, or why they cannot be saved. */
type Parsed = { patch: MetadataPatch } | { error: string };

/**
 * The YouTube title, description, hashtags and chapters of the project (F4.20): written here or by
 * an AI client, saved as undoable edits, copied into YouTube's upload form.
 */
export function VideoDetails({ details, partOnly }: { details: MetadataView; partOnly: boolean }) {
  const empty = details.title === "" && details.uploadText === "";
  // Until the user folds it: open once there is something to see, also when an AI client writes it.
  const [toggled, setToggled] = useState<boolean | null>(null);
  const open = toggled ?? !empty;
  // The save still running, if any: leaving a field for a copy button starts one.
  const saving = useRef<Promise<MetadataView | undefined> | null>(null);
  const td = t.export.details;

  const save = (patch: MetadataPatch) => {
    const save = run(commands.setProjectMetadata(patch)).finally(() => {
      if (saving.current === save) saving.current = null;
    });
    saving.current = save;
    return save;
  };
  const copy = async (text: (details: MetadataView) => string) => {
    try {
      if (saving.current === null) await navigator.clipboard.writeText(text(details));
      else {
        // WebKit (macOS) allows a copy only right in the click, so the clipboard gets a promise.
        const saved = saving.current.then((d) => new Blob([text(d ?? details)], { type: "text/plain" }));
        await navigator.clipboard.write([new ClipboardItem({ "text/plain": saved })]);
      }
      showToast({ tone: "success", text: td.copied });
    } catch (error) {
      logError(error);
      showToast({ tone: "error", text: td.copyFailed });
    }
  };

  return (
    <div className="grid gap-3">
      <button
        type="button"
        aria-expanded={open}
        data-testid="export-details-toggle"
        onClick={() => setToggled(!open)}
        className="flex w-fit items-center gap-1 rounded-sm text-sm text-muted-foreground hover:text-foreground focus-visible:ring-1 focus-visible:ring-ring focus-visible:outline-none"
      >
        <ChevronDown className={cn("size-4 transition-transform", !open && "-rotate-90")} aria-hidden />
        {td.section}
      </button>
      {open && (
        <>
          <DraftField
            label={td.title}
            stored={details.title}
            parse={(title) => ({ patch: { title } })}
            save={save}
            testId="export-details-title"
            maxLength={MAX_TITLE}
          />
          <DraftField
            label={td.description}
            stored={details.description}
            parse={(description) => ({ patch: { description } })}
            save={save}
            testId="export-details-description"
            maxLength={MAX_DESCRIPTION}
            rows={4}
          />
          <DraftField
            label={td.chapters}
            stored={chaptersText(details.chapters)}
            parse={(text) => {
              const parsed = parseChapters(text, details.chapters);
              if ("chapters" in parsed) return { patch: { chapters: parsed.chapters } };
              const message = parsed.problem === "format" ? td.badChapterLine : td.sameChapterTime;
              return { error: message(parsed.line) };
            }}
            save={save}
            testId="export-details-chapters"
            placeholder={td.chaptersPlaceholder}
            rows={6}
          />
          {partOnly && details.chapters.length > 0 && (
            <p className="text-xs text-muted-foreground">{td.chaptersRange}</p>
          )}
          <DraftField
            label={td.hashtags}
            stored={hashtagsText(details.hashtags)}
            parse={(text) => ({ patch: { hashtags: parseHashtags(text) } })}
            save={save}
            testId="export-details-hashtags"
            placeholder={td.hashtagsPlaceholder}
          />
          {details.issues.length > 0 && (
            <ul className="grid gap-1 text-xs" data-testid="export-details-issues">
              {details.issues.map((issue) => (
                <li key={issue} className="flex items-start gap-1.5">
                  <TriangleAlert className="size-4 shrink-0 text-warning" aria-hidden />
                  <span>{td.issues[issue]}</span>
                </li>
              ))}
            </ul>
          )}
          <div className="flex flex-wrap gap-2">
            <CopyButton testId="export-details-copy-title" onCopy={() => void copy((d) => d.title)}>
              {td.copyTitle}
            </CopyButton>
            <CopyButton testId="export-details-copy" onCopy={() => void copy((d) => d.uploadText)}>
              {td.copyDescription}
            </CopyButton>
          </div>
          <p className="text-xs text-muted-foreground">{td.hint}</p>
        </>
      )}
    </div>
  );
}

function CopyButton({
  testId,
  onCopy,
  children,
}: {
  testId: string;
  onCopy: () => void;
  children: ReactNode;
}) {
  return (
    <Button type="button" variant="outline" size="xs" data-testid={testId} onClick={onCopy}>
      <Copy aria-hidden />
      {children}
    </Button>
  );
}

/**
 * A text saved as one edit when the user leaves it, also by closing the dialog. A text that cannot
 * be read or was refused stays as typed.
 */
function DraftField({
  label,
  stored,
  parse,
  save,
  testId,
  maxLength,
  placeholder,
  rows,
}: {
  label: string;
  stored: string;
  parse: (text: string) => Parsed;
  save: (patch: MetadataPatch) => Promise<MetadataView | undefined>;
  testId: string;
  maxLength?: number;
  placeholder?: string;
  /** Lines of a multi-line field; one line without. */
  rows?: number;
}) {
  const id = useId();
  const [draft, setDraft] = useState<string | null>(null);
  // What leaving the field saves, kept outside the render for the unmount.
  const unsaved = useRef<(() => Promise<MetadataView | undefined>) | null>(null);
  const parsed = draft === null ? null : parse(draft);
  const error = parsed && "error" in parsed ? parsed.error : null;

  const change = (text: string) => {
    setDraft(text);
    const next = parse(text);
    unsaved.current = "patch" in next && text !== stored ? () => save(next.patch) : null;
  };
  const commit = async () => {
    const pending = unsaved.current;
    unsaved.current = null;
    if (pending === null) {
      if (error === null && draft === stored) setDraft(null);
      return;
    }
    const saved = await pending();
    // Typed on meanwhile: the newer draft stays.
    if (saved) setDraft((current) => (current === draft ? null : current));
  };
  useEffect(() => () => void unsaved.current?.(), []);

  const shared = {
    id,
    "data-testid": testId,
    value: draft ?? stored,
    maxLength,
    placeholder,
    spellCheck: true,
    "aria-invalid": error !== null || undefined,
    onBlur: () => void commit(),
  };
  return (
    <Field label={label} htmlFor={id}>
      {rows === undefined ? (
        <Input
          {...shared}
          onChange={(e) => change(e.target.value)}
          onKeyDown={(e) => {
            // Enter would start the export.
            if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
            e.preventDefault();
            void commit();
          }}
        />
      ) : (
        <textarea {...shared} rows={rows} className={TEXTAREA} onChange={(e) => change(e.target.value)} />
      )}
      {error !== null && (
        <p role="alert" className="text-xs text-destructive">
          {error}
        </p>
      )}
    </Field>
  );
}
