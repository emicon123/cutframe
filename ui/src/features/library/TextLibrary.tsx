/**
 * The Library's UI-only **Text** tab (F2.16, F2.17, F2.19; design `text-advanced.md` §2, §6.3):
 * *Templates*, bundled *Styles* and the user's *My styles*, filtered by the panel's search box on
 * their localised names. Tiles are CSS samples of the style (`sampleStyle.ts`). A style click
 * applies to the selected titles, or adds a title with it at the playhead; a template click adds
 * the template at the playhead. Deleting an own style asks first; it is app data, not undoable.
 */
import { X } from "lucide-react";
import { type CSSProperties, type ReactNode, useEffect, useState } from "react";
import { useStore } from "zustand";

import type { TextStyle } from "@/bindings";
import { Button } from "@/components/ui/button";
import { isTextClip } from "@/features/text/addText";
import { TEXT_PRESETS, TEXT_TEMPLATES } from "@/features/text/presets";
import { sampleBoxCss, sampleTextCss } from "@/features/text/sampleStyle";
import { addTemplate, applyTextStyle } from "@/features/text/textLibraryActions";
import { deleteTextPreset, loadTextPresets, useTextPresetStore } from "@/features/text/textPresetStore";
import { firstLine } from "@/features/text/textGesture";
import { locale, t } from "@/i18n";
import { confirmDialog } from "@/lib/dialogs";
import { useProjectStore } from "@/stores/projectStore";
import { selectionStore } from "@/stores/selectionStore";

import { Chip } from "./Chip";
import { localized } from "./effects";

export type TextCategory = "templates" | "styles" | "mine";

const CATEGORIES: readonly TextCategory[] = ["templates", "styles", "mine"];

/** Every whitespace-separated term of `query` is in `name` (case-insensitively). */
export function matchesQuery(name: string, query: string): boolean {
  const terms = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const lower = name.toLowerCase();
  return terms.every((term) => lower.includes(term));
}

export function TextLibrary({ query }: { query: string }) {
  const [category, setCategory] = useState<TextCategory>("templates");
  const tl = t.library.text;
  const labels: Record<TextCategory, string> = {
    templates: tl.templates,
    styles: tl.styles,
    mine: tl.myStyles,
  };
  return (
    <>
      <div
        role="group"
        aria-label={tl.categoriesLabel}
        className="flex shrink-0 flex-wrap gap-1 border-b px-2 py-1"
      >
        {CATEGORIES.map((key) => (
          <Chip
            key={key}
            active={key === category}
            onClick={() => setCategory(key)}
            testId={`text-library-${key}`}
          >
            {labels[key]}
          </Chip>
        ))}
      </div>
      {category === "templates" ? (
        <Templates query={query} />
      ) : category === "styles" ? (
        <Styles query={query} />
      ) : (
        <OwnStyles query={query} />
      )}
    </>
  );
}

function Grid({ children }: { children: ReactNode }) {
  return (
    <ul className="grid min-h-0 flex-1 auto-rows-min grid-cols-2 gap-2 overflow-y-auto p-2">{children}</ul>
  );
}

function NoMatches() {
  return (
    <p className="flex flex-1 items-center justify-center p-6 text-center text-xs text-muted-foreground">
      {t.library.noMatches}
    </p>
  );
}

function Templates({ query }: { query: string }) {
  const visible = TEXT_TEMPLATES.filter((template) => matchesQuery(localized(template.name, locale), query));
  if (visible.length === 0) return <NoMatches />;
  return (
    <Grid>
      {visible.map((template) => {
        const name = localized(template.name, locale);
        return (
          <Tile
            key={template.id}
            name={name}
            sample={firstLine(localized(template.text, locale))}
            style={template.style}
            label={t.library.text.addTemplate(name)}
            testId={`text-template-${template.id}`}
            onClick={() => void addTemplate(template)}
          />
        );
      })}
    </Grid>
  );
}

/** Whether a style click applies to the selection (some title selected) or adds a title. */
function useTitlesSelected(): boolean {
  const selected = useStore(selectionStore, (state) => state.clips);
  return useProjectStore((state) => {
    const tracks = state.state?.project.tracks ?? [];
    return selected.some((id) => isTextClip(tracks, id));
  });
}

function Styles({ query }: { query: string }) {
  const titles = useTitlesSelected();
  const visible = TEXT_PRESETS.filter((preset) => matchesQuery(localized(preset.name, locale), query));
  if (visible.length === 0) return <NoMatches />;
  return (
    <Grid>
      {visible.map((preset) => {
        const name = localized(preset.name, locale);
        return (
          <Tile
            key={preset.id}
            name={name}
            sample={t.library.text.sample}
            style={preset.style}
            label={titles ? t.library.text.applyStyle(name) : t.library.text.addStyled(name)}
            testId={`text-style-${preset.id}`}
            onClick={() => void applyTextStyle(preset.style)}
          />
        );
      })}
    </Grid>
  );
}

function OwnStyles({ query }: { query: string }) {
  const presets = useTextPresetStore((state) => state.presets);
  const titles = useTitlesSelected();
  useEffect(() => {
    void loadTextPresets();
  }, []);
  if (presets === null) return null;
  if (presets.length === 0) {
    return (
      <p className="flex flex-1 items-center justify-center p-6 text-center text-xs text-muted-foreground">
        {t.library.text.noOwnStyles}
      </p>
    );
  }
  const visible = presets.filter((preset) => matchesQuery(preset.name, query));
  if (visible.length === 0) return <NoMatches />;
  return (
    <Grid>
      {visible.map((preset) => (
        <Tile
          key={preset.id}
          name={preset.name}
          sample={t.library.text.sample}
          style={preset.style}
          label={titles ? t.library.text.applyStyle(preset.name) : t.library.text.addStyled(preset.name)}
          testId={`text-own-style-${preset.id}`}
          onClick={() => void applyTextStyle(preset.style)}
          onDelete={() => {
            void confirmDialog(t.library.text.confirmDelete(preset.name), { kind: "warning" }).then((yes) => {
              if (yes) void deleteTextPreset(preset.id);
            });
          }}
        />
      ))}
    </Grid>
  );
}

/** Sample text is drawn at this size; em lengths of the style scale with it. */
const SAMPLE_SIZE: CSSProperties = { fontSize: "1.375rem", lineHeight: 1.1 };

function Tile({
  name,
  sample,
  style,
  label,
  testId,
  onClick,
  onDelete,
}: {
  name: string;
  sample: string;
  style: TextStyle;
  label: string;
  testId: string;
  onClick: () => void;
  onDelete?: () => void;
}) {
  return (
    <li className="group relative flex min-w-0 flex-col overflow-hidden rounded-md border bg-card">
      <button
        type="button"
        aria-label={label}
        title={label}
        data-testid={testId}
        className="flex aspect-video w-full items-center justify-center overflow-hidden bg-timeline px-1 hover:ring-2 hover:ring-ring focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
        onClick={onClick}
      >
        <span className="max-w-full truncate" style={{ ...SAMPLE_SIZE, ...sampleBoxCss(style) }}>
          <span style={sampleTextCss(style)}>{sample}</span>
        </span>
      </button>
      <div className="flex min-w-0 items-center gap-0.5 py-0.5 pr-0.5 pl-1.5">
        <span className="min-w-0 flex-1 truncate py-0.5 text-xs" title={name}>
          {name}
        </span>
        {onDelete && (
          <Button
            variant="ghost"
            size="icon-xs"
            aria-label={t.library.text.deleteStyle(name)}
            title={t.library.text.deleteStyle(name)}
            data-testid={`${testId}-delete`}
            onClick={onDelete}
          >
            <X aria-hidden />
          </Button>
        )}
      </div>
    </li>
  );
}
