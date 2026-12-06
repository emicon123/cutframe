/**
 * The *Library* tab of the left panel (F2.44–F2.47, design `effects.md` §7): the installed effect
 * packages, grouped by kind and category, searchable by localized name and tags, with favourites.
 * A tile is a drag source with a typed payload; an animation tile also applies its preset to the
 * selected clips on click (task 0580). The other kinds' drop targets arrive with tasks 0540/0550.
 *
 * Package names, descriptions and tags come from the catalog (ADR-0008 §7): only category and kind
 * keys are translated here.
 */
import { CircleAlert, Loader, Search, Sparkles, Star, X } from "lucide-react";
import { type CSSProperties, type ReactNode, useEffect, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { useStore } from "zustand";

import { commands, type EffectInfo_Serialize, type EffectKind } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { usePreferencesStore } from "@/features/preferences/preferencesStore";
import { locale, t } from "@/i18n";
import { cn } from "@/lib/utils";
import { run } from "@/stores/appStore";
import { selectionStore } from "@/stores/selectionStore";

import {
  animationSlotFor,
  beginLibraryDrag,
  categoriesOf,
  effectPreviewUrl,
  kindsOf,
  localized,
  visibleEffects,
} from "./effects";
import { retryEffects, toggleFavoriteEffect, useLibraryStore } from "./libraryStore";

/** Referentially stable: an empty favourites list for the selectors. */
const NO_FAVORITES: readonly string[] = [];

/** `tabs`: the left panel's tab switch, shown in place of the title. */
export function LibraryPanel({ tabs }: { tabs?: ReactNode }) {
  const { effects, status } = useLibraryStore(useShallow((s) => ({ effects: s.effects, status: s.status })));
  const load = useLibraryStore((s) => s.load);
  useEffect(() => {
    void load();
  }, [load]);

  return (
    <section
      className="flex h-full flex-col bg-panel"
      aria-label={t.library.title}
      // Timeline shortcuts (Delete, Ctrl+C/X/V/D, Ctrl+A) do not act while focus is in here.
      data-shortcut-scope="library"
    >
      <header className="flex h-9 shrink-0 items-center justify-between border-b px-3">
        {tabs ?? <h2 className="font-semibold">{t.library.title}</h2>}
      </header>
      {status === "failed" ? (
        <FailedState />
      ) : effects === null ? (
        <LoadingState />
      ) : effects.length === 0 ? (
        <EmptyState />
      ) : (
        <Browser effects={effects} />
      )}
    </section>
  );
}

/** Search, kind tabs, category chips and the tiles of the packages that pass all three. */
function Browser({ effects }: { effects: EffectInfo_Serialize[] }) {
  const [kind, setKind] = useState<EffectKind | null>(null);
  const [category, setCategory] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [favouritesOnly, setFavouritesOnly] = useState(false);
  const favorites = usePreferencesStore((s) => s.preferences?.favoriteEffects ?? NO_FAVORITES);

  const kinds = kindsOf(effects);
  const activeKind = kind !== null && kinds.includes(kind) ? kind : (kinds[0] ?? null);
  if (activeKind === null) return <EmptyState />;
  const categories = categoriesOf(effects, activeKind);
  const activeCategory = category !== null && categories.includes(category) ? category : null;
  const visible = visibleEffects(effects, {
    kind: activeKind,
    category: activeCategory,
    query,
    favorites,
    favouritesOnly,
    locale,
  });

  return (
    <>
      <div className="flex shrink-0 items-center gap-1 border-b px-2 py-1">
        <div className="relative min-w-0 flex-1">
          <Search
            className="pointer-events-none absolute top-1/2 left-2 size-3.5 -translate-y-1/2 text-muted-foreground"
            aria-hidden
          />
          <Input
            type="search"
            value={query}
            placeholder={t.library.searchPlaceholder}
            aria-label={t.library.search}
            className="h-7 pr-7 pl-7 text-xs md:text-xs [&::-webkit-search-cancel-button]:hidden"
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Escape" && query !== "") {
                event.stopPropagation();
                setQuery("");
              }
            }}
          />
          {query !== "" && (
            <Button
              variant="ghost"
              size="icon-xs"
              className="absolute top-1/2 right-0.5 -translate-y-1/2"
              aria-label={t.library.clearSearch}
              onClick={() => setQuery("")}
            >
              <X aria-hidden />
            </Button>
          )}
        </div>
        <Button
          variant="ghost"
          size="icon-xs"
          aria-label={t.library.favouritesOnly}
          title={t.library.favouritesOnly}
          aria-pressed={favouritesOnly}
          className={cn(favouritesOnly && "text-primary")}
          onClick={() => setFavouritesOnly((on) => !on)}
        >
          <Star className={cn(favouritesOnly && "fill-current")} aria-hidden />
        </Button>
      </div>

      {kinds.length > 1 && (
        <div
          role="tablist"
          aria-label={t.library.kindsLabel}
          className="flex shrink-0 gap-1 overflow-x-auto border-b px-2 py-1"
        >
          {kinds.map((key) => (
            <Chip
              key={key}
              tab
              active={key === activeKind}
              onClick={() => {
                setKind(key);
                setCategory(null);
              }}
            >
              {t.library.kinds[key]}
            </Chip>
          ))}
        </div>
      )}

      {categories.length > 1 && (
        <div className="flex shrink-0 flex-wrap gap-1 border-b px-2 py-1">
          <Chip active={activeCategory === null} onClick={() => setCategory(null)}>
            {t.library.all}
          </Chip>
          {categories.map((key) => (
            <Chip key={key} active={key === activeCategory} onClick={() => setCategory(key)}>
              {categoryText(key)}
            </Chip>
          ))}
        </div>
      )}

      {visible.length > 0 ? (
        <ul className="grid min-h-0 flex-1 auto-rows-min grid-cols-2 gap-2 overflow-y-auto p-2">
          {visible.map((effect) => (
            <EffectTile key={effect.id} effect={effect} favorite={favorites.includes(effect.id)} />
          ))}
        </ul>
      ) : (
        <div className="flex flex-1 flex-col items-center justify-center gap-2 p-6 text-center text-xs text-muted-foreground">
          <p>{t.library.noMatches}</p>
          <Button
            variant="outline"
            size="xs"
            onClick={() => {
              setQuery("");
              setCategory(null);
              setFavouritesOnly(false);
            }}
          >
            {t.library.clearFilters}
          </Button>
        </div>
      )}
    </>
  );
}

/** One package: its preview strip (animated on hover only) or a placeholder, its name and a star. */
function EffectTile({ effect, favorite }: { effect: EffectInfo_Serialize; favorite: boolean }) {
  const name = localized(effect.name, locale);
  const star = favorite ? t.library.removeFavorite(name) : t.library.addFavorite(name);
  // Animations apply to the selection on click (task 0580); every kind still drags.
  const selected = useStore(selectionStore, (state) => state.clips);
  const slot = animationSlotFor(effect);
  const apply =
    slot !== null && selected.length > 0
      ? () => void run(commands.setClipAnimation([...selected], slot, effect.id, null))
      : null;
  const hint = apply ? t.library.applyToSelection(name) : t.library.dragHint(name);
  return (
    <li className="group relative flex min-w-0 flex-col overflow-hidden rounded-md border bg-card">
      <div
        draggable
        onDragStart={(event) => beginLibraryDrag(event.dataTransfer, effect)}
        onClick={apply ?? undefined}
        onKeyDown={
          apply
            ? (event) => {
                if (event.key === "Enter" || event.key === " ") {
                  event.preventDefault();
                  apply();
                }
              }
            : undefined
        }
        role={apply ? "button" : undefined}
        tabIndex={apply ? 0 : undefined}
        aria-label={apply ? hint : undefined}
        title={hint}
        className={cn(
          "aspect-video w-full cursor-grab bg-timeline active:cursor-grabbing",
          apply && "hover:ring-2 hover:ring-ring focus-visible:ring-2 focus-visible:outline-none",
        )}
      >
        {effect.preview !== null ? (
          <div
            className="effect-preview size-full"
            style={
              {
                backgroundImage: `url("${effectPreviewUrl(effect.id, effect.preview)}")`,
                "--fx-frames": effect.preview.frames,
              } as CSSProperties
            }
          />
        ) : (
          <div className="flex size-full items-center justify-center text-muted-foreground">
            <Sparkles className="size-5" aria-hidden />
          </div>
        )}
      </div>
      <div className="flex min-w-0 items-center gap-0.5 py-0.5 pr-0.5 pl-1.5">
        <span className="min-w-0 flex-1 truncate text-xs" title={name}>
          {name}
        </span>
        <Button
          variant="ghost"
          size="icon-xs"
          aria-label={star}
          title={star}
          aria-pressed={favorite}
          onClick={() => void toggleFavoriteEffect(effect.id)}
        >
          <Star className={cn(favorite && "fill-current text-primary")} aria-hidden />
        </Button>
      </div>
    </li>
  );
}

function Chip({
  active,
  onClick,
  children,
  tab = false,
}: {
  active: boolean;
  onClick: () => void;
  children: ReactNode;
  /** Inside a tablist: the chip is a tab rather than a toggle button. */
  tab?: boolean;
}) {
  return (
    <button
      type="button"
      role={tab ? "tab" : undefined}
      aria-selected={tab ? active : undefined}
      aria-pressed={tab ? undefined : active}
      className={cn(
        "shrink-0 rounded-md px-1.5 py-0.5 text-2xs font-semibold text-muted-foreground hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none",
        active && "bg-accent text-foreground",
      )}
      onClick={onClick}
    >
      {children}
    </button>
  );
}

/** A category key from the package, in the UI language. */
function categoryText(key: string): string {
  const categories: Readonly<Record<string, string>> = t.library.categories;
  return categories[key] ?? key;
}

function LoadingState() {
  return (
    <div className="flex flex-1 items-center justify-center gap-2 p-6 text-xs text-muted-foreground">
      <Loader className="size-4 animate-spin" aria-hidden />
      {t.library.loading}
    </div>
  );
}

function FailedState() {
  return (
    <div
      role="alert"
      className="flex flex-1 flex-col items-center justify-center gap-2 p-6 text-center text-xs text-muted-foreground"
    >
      <CircleAlert className="size-5 text-destructive" aria-hidden />
      <p>{t.library.failed}</p>
      <Button variant="outline" size="xs" onClick={retryEffects}>
        {t.library.retry}
      </Button>
    </div>
  );
}

function EmptyState() {
  return (
    <div className="flex flex-1 flex-col items-center justify-center gap-2 p-6 text-center text-muted-foreground">
      <Sparkles className="size-8 opacity-60" aria-hidden />
      <p className="font-medium text-foreground">{t.library.empty}</p>
      <p className="text-xs">{t.library.emptyHint}</p>
    </div>
  );
}
