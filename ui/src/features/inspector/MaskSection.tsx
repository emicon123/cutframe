/**
 * Inspector → Mask (F2.64, F2.65; design `compositing.md` §2, §5): a row of shapes with "None",
 * then the chosen shape's sliders (size, rotation, roundness, feather; each a gesture with a
 * keyframe diamond) and Invert. A shape tile adds the `mask` package or changes its shape; the
 * centre, size and rotation can also be dragged on the preview while the clip is selected.
 */
import { Ban, Circle, Heart, type LucideIcon, Minus, RectangleHorizontal, Rows2, Star } from "lucide-react";

import { Button } from "@/components/ui/button";
import {
  removeMask,
  resetPackage,
  setMaskShape,
  setPackageParam,
} from "@/features/compositing/compositingActions";
import {
  instanceOf,
  MASK_ID,
  MASK_SHAPES,
  type MaskShape,
  type MaskSlider,
  maskInverted,
  maskShape,
  maskSliders,
} from "@/features/compositing/mask";
import type { SliderScale } from "@/features/looks/looks";
import { t } from "@/i18n";

import { CheckField } from "./fields";
import { PackageSlider } from "./packageFields";
import { anyLocked, type SectionProps, shared } from "./sections";

const tm = t.inspector.mask;

const ICONS: Record<MaskShape, LucideIcon> = {
  linear: Minus,
  mirror: Rows2,
  circle: Circle,
  rectangle: RectangleHorizontal,
  heart: Heart,
  star: Star,
};

/** The sliders: sizes in percent of the picture height, rotation in degrees (the manifest ranges). */
const SLIDERS: Record<MaskSlider, { default: number; scale: SliderScale; unit: "percent" | "degrees" }> = {
  width: { default: 0.6, scale: { min: 1, max: 400, step: 1, factor: 100 }, unit: "percent" },
  height: { default: 0.6, scale: { min: 1, max: 400, step: 1, factor: 100 }, unit: "percent" },
  rotation: { default: 0, scale: { min: -360, max: 360, step: 1, factor: 1 }, unit: "degrees" },
  roundness: { default: 0, scale: { min: 0, max: 100, step: 1, factor: 100 }, unit: "percent" },
  feather: { default: 0.02, scale: { min: 0, max: 50, step: 0.5, factor: 100 }, unit: "percent" },
};

export function MaskSection({ targets }: SectionProps) {
  const ids = targets.map((item) => item.clip.id);
  const disabled = anyLocked(targets);
  const shape = shared(
    targets,
    (item) => {
      const instance = instanceOf(item.clip, MASK_ID);
      return instance ? maskShape(instance) : null;
    },
    null,
  );
  const instances = targets.flatMap((item) => instanceOf(item.clip, MASK_ID) ?? []);
  const inverted = shared(
    targets,
    (item) => {
      const instance = instanceOf(item.clip, MASK_ID);
      return instance ? maskInverted(instance) : false;
    },
    false,
  );
  const current = shape.mixed ? undefined : shape.value;
  // Sliders show once every clip has a mask of one shape.
  const sliders = current && instances.length === targets.length ? maskSliders(current) : [];

  return (
    <>
      <ul className="grid grid-cols-4 gap-1.5" aria-label={tm.shapes} data-testid="inspector-mask-shapes">
        <li>
          <ShapeTile
            label={tm.none}
            Icon={Ban}
            selected={current === null}
            disabled={disabled}
            testId="inspector-mask-none"
            onClick={() => removeMask(ids)}
          />
        </li>
        {MASK_SHAPES.map((id) => (
          <li key={id}>
            <ShapeTile
              label={tm.shape[id]}
              Icon={ICONS[id]}
              selected={current === id}
              disabled={disabled}
              testId={`inspector-mask-${id}`}
              onClick={() => setMaskShape(ids, id)}
            />
          </li>
        ))}
      </ul>
      {instances.some((instance) => instance.missing) && (
        <p className="text-xs text-muted-foreground">{tm.missing}</p>
      )}
      {sliders.length > 0 && (
        <>
          {sliders.map((param) => {
            const spec = SLIDERS[param];
            return (
              <PackageSlider
                key={param}
                targets={targets}
                effect={MASK_ID}
                param={{ id: param, default: spec.default }}
                label={tm.params[param]}
                scale={spec.scale}
                unit={spec.unit === "percent" ? t.inspector.units.percent : t.inspector.units.degrees}
                disabled={disabled}
                testId={`inspector-mask-${param}`}
              />
            );
          })}
          <CheckField
            label={tm.invert}
            checked={inverted.value}
            mixed={inverted.mixed}
            disabled={disabled}
            onChange={(on) => setPackageParam(ids, MASK_ID, "invert", on)}
          />
          <p className="text-xs text-muted-foreground">{tm.hint}</p>
          <div>
            <Button
              variant="outline"
              size="xs"
              disabled={disabled}
              data-testid="inspector-mask-reset"
              onClick={() => resetPackage(ids, MASK_ID)}
            >
              {tm.reset}
            </Button>
          </div>
        </>
      )}
    </>
  );
}

function ShapeTile({
  label,
  Icon,
  selected,
  disabled,
  testId,
  onClick,
}: {
  label: string;
  Icon: LucideIcon;
  selected: boolean;
  disabled: boolean;
  testId: string;
  onClick: () => void;
}) {
  return (
    <Button
      variant={selected ? "secondary" : "outline"}
      className="h-auto w-full flex-col gap-0.5 px-1 py-1.5 text-2xs"
      aria-pressed={selected}
      title={label}
      disabled={disabled}
      data-testid={testId}
      onClick={onClick}
    >
      <Icon aria-hidden className="size-4" />
      <span className="truncate">{label}</span>
    </Button>
  );
}
