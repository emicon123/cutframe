/**
 * Inspector → Filter (F2.28, F2.33; design `effects.md` task 0540 §J): a grid of the installed
 * filters by category with "None", the intensity of the chosen one (a gesture with a keyframe
 * diamond) and "Apply to all". A click on a tile puts that filter on every selected clip,
 * replacing its filter (one per clip); "None" removes it.
 */
import { Ban, Sparkles } from "lucide-react";
import type { CSSProperties } from "react";

import type { EffectInfo_Serialize } from "@/bindings";
import { Button } from "@/components/ui/button";
import { CATEGORY_ORDER, effectPreviewUrl, localized } from "@/features/library/effects";
import { applyLook, applyLookToAll, lookParamSender, removeLook } from "@/features/looks/lookActions";
import { filterGroups, lookOf, MIX_PARAM, MIX_SCALE } from "@/features/looks/looks";
import { locale, t } from "@/i18n";
import { cn } from "@/lib/utils";

import { LookEnabledButton, LookSlider, useLookCatalog } from "./lookFields";
import { anyLocked, type SectionProps, shared } from "./sections";

const tf = t.inspector.filter;

export function FilterSection({ targets }: SectionProps) {
  const { effects, kinds } = useLookCatalog();
  const ids = targets.map((item) => item.clip.id);
  const disabled = anyLocked(targets);
  const instances = targets.flatMap((item) => lookOf(item.clip, "filter", kinds) ?? []);
  const current = shared(targets, (item) => lookOf(item.clip, "filter", kinds)?.effect.id ?? null, null);
  const selected = current.mixed ? undefined : current.value;
  const missing = instances.some((instance) => instance.missing);
  const [only] = targets;
  // Apply to all copies from one clip that draws (Rust's rule for the source).
  const canApplyToAll = targets.length === 1 && only?.clip.visual != null && instances.length === 1;

  if (effects === null) return <p className="text-xs text-muted-foreground">{tf.loading}</p>;
  const groups = filterGroups(effects, CATEGORY_ORDER.filter);

  return (
    <>
      <div className="flex flex-col gap-2" data-testid="inspector-filter-grid">
        <ul className="grid grid-cols-3 gap-1.5">
          <li>
            <PackageTile
              name={tf.none}
              title={tf.noneHint}
              selected={selected === null}
              disabled={disabled}
              testId="inspector-filter-none"
              onClick={() => removeLook(ids, "filter")}
            />
          </li>
        </ul>
        {groups.map((group) => (
          <div key={group.category} className="flex flex-col gap-1">
            <span className="text-2xs font-semibold text-muted-foreground">
              {categoryText(group.category)}
            </span>
            <ul className="grid grid-cols-3 gap-1.5">
              {group.effects.map((effect) => (
                <li key={effect.id}>
                  <PackageTile
                    name={localized(effect.name, locale)}
                    title={tf.apply(localized(effect.name, locale))}
                    effect={effect}
                    selected={selected === effect.id}
                    disabled={disabled}
                    testId={`inspector-filter-${effect.id}`}
                    onClick={() => void applyLook(ids, effect.id)}
                  />
                </li>
              ))}
            </ul>
          </div>
        ))}
      </div>
      {missing && <p className="text-xs text-muted-foreground">{tf.missing}</p>}
      {instances.length > 0 && (
        <LookSlider
          targets={targets}
          kind="filter"
          kinds={kinds}
          param={{ id: MIX_PARAM, default: 1 }}
          label={tf.intensity}
          scale={MIX_SCALE}
          disabled={disabled}
          send={lookParamSender(ids, "filter", MIX_PARAM)}
          testId="inspector-filter-intensity"
        />
      )}
      {instances.length > 0 && (
        <div className="flex items-center gap-1">
          <LookEnabledButton instances={instances} ids={ids} kind="filter" disabled={disabled} />
          <Button
            variant="outline"
            size="xs"
            className="ml-auto"
            title={tf.applyToAllHint}
            disabled={disabled || !canApplyToAll}
            data-testid="inspector-filter-apply-all"
            onClick={() => only && applyLookToAll(only.clip.id, "filter")}
          >
            {tf.applyToAll}
          </Button>
        </div>
      )}
    </>
  );
}

/** A package tile of an inspector grid (filters, transitions): its preview strip and name. */
export function PackageTile({
  name,
  title,
  effect,
  selected,
  disabled,
  testId,
  onClick,
}: {
  name: string;
  title: string;
  effect?: EffectInfo_Serialize;
  selected: boolean;
  disabled: boolean;
  testId: string;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      title={title}
      aria-label={title}
      aria-pressed={selected}
      data-testid={testId}
      disabled={disabled}
      className={cn(
        "group flex w-full min-w-0 flex-col overflow-hidden rounded-md border bg-card text-left focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none disabled:opacity-50",
        selected && "border-primary ring-1 ring-primary",
      )}
      onClick={onClick}
    >
      <span className="block aspect-video w-full bg-timeline">
        {effect?.preview ? (
          <span
            className="effect-preview block size-full"
            style={
              {
                backgroundImage: `url("${effectPreviewUrl(effect.id, effect.preview)}")`,
                "--fx-frames": effect.preview.frames,
              } as CSSProperties
            }
          />
        ) : (
          <span className="flex size-full items-center justify-center text-muted-foreground">
            {effect ? <Sparkles className="size-4" aria-hidden /> : <Ban className="size-4" aria-hidden />}
          </span>
        )}
      </span>
      <span className={cn("truncate px-1 py-0.5 text-2xs", selected && "text-primary")}>{name}</span>
    </button>
  );
}

/** A category key from the package, in the UI language. */
export function categoryText(key: string): string {
  const categories: Readonly<Record<string, string>> = t.library.categories;
  return categories[key] ?? key;
}
