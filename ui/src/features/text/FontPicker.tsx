/**
 * The font family of the selected titles (F2.04, F2.05; design `text.md` §2): a button with the
 * family and a missing-font badge, opening a searchable list grouped Bundled / Imported / System
 * inline in the inspector (no popover, so nothing can reach over the native preview), plus
 * *Import font…*. Names are shown in the UI font (no previews, a non-goal).
 */
import { ChevronDown, ChevronUp, TriangleAlert } from "lucide-react";
import { useDeferredValue, useEffect, useId, useState } from "react";

import { DEFAULT_FONT_FAMILY } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { t } from "@/i18n";
import { cn } from "@/lib/utils";

import { groupFonts, importFontsFromDialog, isMissingFont, loadFonts, useFontStore } from "./fonts";

export type FontPickerProps = {
  /** The family of the primary title. */
  family: string;
  /** The selected titles use different families. */
  mixed?: boolean;
  disabled?: boolean;
  /** A family was picked or imported: one `setTextStyle` commit. */
  onPick: (family: string) => void;
};

export function FontPicker({ family, mixed = false, disabled = false, onPick }: FontPickerProps) {
  const fonts = useFontStore((s) => s.fonts);
  const [open, setOpen] = useState(false);
  const listId = useId();
  useEffect(() => void loadFonts(), []);
  const missing = !mixed && isMissingFont(fonts, family);
  const shown = mixed ? t.inspector.mixed : family;

  return (
    <div className="flex flex-col gap-1.5">
      <span className="text-xs text-muted-foreground">{t.text.fonts.family}</span>
      <div className="flex items-center gap-2">
        <Button
          variant="outline"
          size="sm"
          className="min-w-0 flex-1 justify-between"
          aria-label={t.text.fonts.choose(shown)}
          aria-expanded={open}
          aria-controls={open ? listId : undefined}
          disabled={disabled}
          onClick={() => setOpen((value) => !value)}
        >
          <span className={cn("truncate", mixed && "text-muted-foreground")}>{shown}</span>
          {open ? <ChevronUp aria-hidden /> : <ChevronDown aria-hidden />}
        </Button>
        {missing && (
          <span
            role="status"
            title={t.text.fonts.missingTip(family, DEFAULT_FONT_FAMILY)}
            className="flex shrink-0 items-center gap-1 rounded-sm bg-destructive/15 px-1.5 py-0.5 text-xs text-destructive"
          >
            <TriangleAlert className="size-3" aria-hidden />
            {t.text.fonts.missing}
            <span className="sr-only">{t.text.fonts.missingTip(family, DEFAULT_FONT_FAMILY)}</span>
          </span>
        )}
      </div>
      {open && (
        <FontList
          id={listId}
          current={mixed ? null : family}
          onPick={(picked) => {
            setOpen(false);
            if (mixed || picked !== family) onPick(picked);
          }}
          onImport={() =>
            void importFontsFromDialog().then((imported) => {
              if (imported === null) return;
              setOpen(false);
              onPick(imported);
            })
          }
        />
      )}
    </div>
  );
}

function FontList({
  id,
  current,
  onPick,
  onImport,
}: {
  id: string;
  current: string | null;
  onPick: (family: string) => void;
  onImport: () => void;
}) {
  const fonts = useFontStore((s) => s.fonts);
  const [query, setQuery] = useState("");
  // Hundreds of system families: typing stays responsive while the list filters.
  const deferred = useDeferredValue(query);
  const groups = fonts ? groupFonts(fonts, deferred) : [];

  return (
    <div id={id} className="flex flex-col gap-1.5 rounded-md border p-1.5">
      <Input
        aria-label={t.text.fonts.search}
        placeholder={t.text.fonts.search}
        className="h-7"
        value={query}
        autoFocus
        onChange={(event) => setQuery(event.target.value)}
      />
      <div className="flex max-h-56 flex-col overflow-y-auto">
        {fonts === null && <p className="p-1.5 text-xs text-muted-foreground">{t.text.fonts.loading}</p>}
        {fonts !== null && groups.length === 0 && (
          <p className="p-1.5 text-xs text-muted-foreground">{t.text.fonts.none}</p>
        )}
        {groups.map((group) => (
          <div key={group.source} role="group" aria-label={t.text.fonts.groups[group.source]}>
            <div className="px-1.5 pt-1.5 pb-0.5 text-xs font-semibold text-muted-foreground">
              {t.text.fonts.groups[group.source]}
            </div>
            {group.families.map((font) => {
              const on = font.family === current;
              return (
                <button
                  key={font.family}
                  type="button"
                  aria-pressed={on}
                  className={cn(
                    "w-full truncate rounded-sm px-1.5 py-1 text-left text-sm outline-none hover:bg-accent focus-visible:ring-[3px] focus-visible:ring-ring/50",
                    on && "bg-secondary text-primary",
                  )}
                  onClick={() => onPick(font.family)}
                >
                  {font.family}
                </button>
              );
            })}
          </div>
        ))}
      </div>
      <Button variant="ghost" size="xs" className="self-start" onClick={onImport}>
        {t.text.fonts.import}
      </Button>
    </div>
  );
}
