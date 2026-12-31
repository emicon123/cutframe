/**
 * Pure logic of the library panel (design `effects.md` §7, §9.1, task 0530): which packages a tab
 * shows, how search and categories narrow them, the favourites list and the drag payload. No React
 * and no IPC, so everything here is testable without a window.
 */
import type { AnimationSlot, EffectInfo_Serialize, EffectKind, EffectPreview } from "@/bindings";
import type { Locale } from "@/i18n";
import { mediaUrl } from "@/ipc/media";

/** Tab order: the order of the kinds in the design. */
export const EFFECT_KINDS: readonly EffectKind[] = ["filter", "adjust", "effect", "transition", "animation"];

/** The category keys of each kind (design §9.1), in display order. */
export const CATEGORY_ORDER: Readonly<Record<EffectKind, readonly string[]>> = {
  filter: ["natural", "warm", "cool", "vintage", "film", "blackWhite", "vivid", "other"],
  adjust: ["adjust"],
  effect: ["basic", "blur", "distort", "glitch", "retro", "light", "frame", "retouch", "other"],
  transition: ["basic", "slide", "zoom", "blur", "glitch", "light", "shape", "other"],
  animation: ["fade", "zoom", "slide", "spin", "bounce", "text", "other"],
};

/**
 * The text in `locale`, else English (design §7: package names and tags are catalog data, and
 * every package must have `en`).
 */
export function localized(text: Readonly<Record<string, string>>, locale: Locale): string {
  return text[locale] ?? text.en ?? Object.values(text)[0] ?? "";
}

/** The kinds that have at least one package, in the tab order. */
export function kindsOf(effects: readonly EffectInfo_Serialize[]): EffectKind[] {
  return EFFECT_KINDS.filter((kind) => effects.some((effect) => effect.kind === kind && !effect.hidden));
}

/**
 * The categories of `kind` present in the catalog: the design's order first, then a key this build
 * does not know (a newer package) alphabetically, so it is never hidden.
 */
export function categoriesOf(effects: readonly EffectInfo_Serialize[], kind: EffectKind): string[] {
  const present = new Set(
    effects.filter((effect) => effect.kind === kind && !effect.hidden).map((effect) => effect.category),
  );
  const known = CATEGORY_ORDER[kind].filter((category) => present.delete(category));
  return [...known, ...[...present].sort()];
}

export type LibraryFilter = {
  kind: EffectKind;
  /** `null` = every category of the kind. */
  category: string | null;
  query: string;
  favorites: readonly string[];
  favouritesOnly: boolean;
  locale: Locale;
};

/**
 * The packages a tab shows, in catalog order (packages load sorted by id): the kind and category,
 * the favourites filter, then every whitespace-separated search term in the localized name or tags
 * (English tags when the locale has none).
 */
export function visibleEffects(
  effects: readonly EffectInfo_Serialize[],
  filter: LibraryFilter,
): EffectInfo_Serialize[] {
  const terms = filter.query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  return effects.filter((effect) => {
    // Mask and chroma key have their own inspector tabs (task 0560), not library tiles.
    if (effect.kind !== filter.kind || effect.hidden) return false;
    if (filter.category !== null && effect.category !== filter.category) return false;
    if (filter.favouritesOnly && !filter.favorites.includes(effect.id)) return false;
    if (terms.length === 0) return true;
    const words = [
      localized(effect.name, filter.locale),
      ...(effect.tags[filter.locale] ?? effect.tags.en ?? []),
    ]
      .join("\n")
      .toLowerCase();
    return terms.every((term) => words.includes(term));
  });
}

/** Adds an id, or removes it; the result is the new `favoriteEffects` (F2.46). */
export function withFavorite(ids: readonly string[], id: string): string[] {
  return ids.includes(id) ? ids.filter((favorite) => favorite !== id) : [...ids, id];
}

/** URL of a package's preview strip; the version makes it immutable (design §6, §9.2). */
export function effectPreviewUrl(id: string, preview: EffectPreview): string {
  return mediaUrl(`effect/${id}/preview?v=${encodeURIComponent(preview.version)}`);
}

/** What a library tile puts on the drag (design §7). */
export type LibraryDrag = { kind: EffectKind; effectId: string };

/** The `dataTransfer` type of a library drag; a drop target ignores anything else. */
export const LIBRARY_MIME = "application/x-cutframe-library";

/** Starts dragging `effect`: a typed payload, plus a copy cursor. */
export function beginLibraryDrag(
  transfer: DataTransfer,
  effect: Pick<EffectInfo_Serialize, "id" | "kind">,
): void {
  const payload: LibraryDrag = { kind: effect.kind, effectId: effect.id };
  transfer.setData(LIBRARY_MIME, JSON.stringify(payload));
  transfer.effectAllowed = "copy";
}

/** The payload of a library drag, or `null` when the drag is not ours. */
export function readLibraryDrag(transfer: Pick<DataTransfer, "getData">): LibraryDrag | null {
  const raw = transfer.getData(LIBRARY_MIME);
  if (raw === "") return null;
  try {
    const value = JSON.parse(raw) as Partial<LibraryDrag>;
    if (typeof value.effectId === "string" && EFFECT_KINDS.includes(value.kind as EffectKind)) {
      return { kind: value.kind as EffectKind, effectId: value.effectId };
    }
  } catch {
    // Not JSON: some other application's drag.
  }
  return null;
}

/**
 * The slot a click on a library tile fills: the first slot of an animation package, `null` for
 * the other kinds (they wait for a drop target). Task 0580: one click applies a motion preset.
 */
export function animationSlotFor(effect: Pick<EffectInfo_Serialize, "kind" | "slots">): AnimationSlot | null {
  return effect.kind === "animation" ? (effect.slots[0] ?? null) : null;
}
