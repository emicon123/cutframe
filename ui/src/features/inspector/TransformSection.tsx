/**
 * Inspector → Transform (F1.70–F1.75, F1.84, F1.85): position in canvas pixels, scale in percent
 * with an aspect lock, rotation with "Rotate 90°", opacity, flip, crop with ratio presets and the
 * fit mode, each with its own reset, plus "Reset all". Every value comes from the model; a slider
 * drag is one gesture (`setClipProperty` with phases), a typed value, toggle or preset one commit.
 * Crop handles in the preview are task 0360.
 */
import { FlipHorizontal2, FlipVertical2, Link2, Link2Off, RotateCw } from "lucide-react";
import { Fragment, type ReactNode, useState } from "react";

import {
  type ClipId,
  commands,
  type CropInsets,
  type EditPhase,
  type FitMode,
  type Flip,
  type PropertyValue,
  type Vec2,
} from "@/bindings";
import { Button } from "@/components/ui/button";
import { t } from "@/i18n";
import { beginGesture, type GestureSender } from "@/ipc/gesture";
import { run } from "@/stores/appStore";

import { FieldGroup, NumberField, ResetButton, SliderField } from "./fields";
import { anyLocked, hasPicture, type InspectorItem, type SectionProps, shared } from "./sections";
import {
  activeCropPreset,
  CROP_PRESETS,
  CROP_SIDES,
  cropForRatio,
  cropWith,
  DEFAULT_VISUAL,
  FIT_MODES,
  flipWith,
  formatCropInset,
  formatOpacity,
  formatPosition,
  formatRotation,
  formatScale,
  isOffDefault,
  num,
  opacityFromPercent,
  parseOpacity,
  parsePosition,
  parseRotation,
  parseScale,
  rotate90,
  ROTATION_SLIDER_LIMIT,
  sameRatio,
  SCALE_SLIDER_MAX,
  scaleToSlider,
  scaleWith,
  sliderToScale,
  VISUAL_KEYS,
  type VisualKey,
  withSignOf,
} from "./transformValues";
import { parseNumber } from "./values";

const visualOf = (item: InspectorItem) => item.clip.visual ?? DEFAULT_VISUAL;

/** A typed value, toggle or preset: one commit, one history entry. */
function commitOnce<V>(send: GestureSender<V>, value: V) {
  void beginGesture(send).commit(value);
}

const sender = (clips: ClipId[]) => (value: PropertyValue, phase: EditPhase) =>
  commands.setClipProperty(clips, value, phase);

export function TransformSection({ targets, project }: SectionProps) {
  // The lock is UI state; it starts on when every clip is scaled uniformly.
  const [aspectLocked, setAspectLocked] = useState(() =>
    targets.every((item) => {
      const { x, y } = visualOf(item).scale.value;
      return Math.abs(num(x, 1)) === Math.abs(num(y, 1));
    }),
  );
  // Properties are per clip (Rust does not expand links here). Crop and fit only change clips
  // with a picture from a file.
  const pictured = targets.filter(hasPicture);
  const ids = targets.map((item) => item.clip.id);
  const pictureIds = pictured.map((item) => item.clip.id);
  const disabled = anyLocked(targets);
  const { width, height } = project.settings;
  const set = sender(ids);

  const reset = (keys: VisualKey[], clips: ClipId[]) => void run(commands.resetClipProperties(clips, keys));
  const canReset = (key: VisualKey, items: readonly InspectorItem[]) =>
    items.some((item) => isOffDefault(visualOf(item), key));
  const resetButton = (key: VisualKey, items: readonly InspectorItem[] = targets) => (
    <ResetButton
      label={t.inspector.transform.resets[key]}
      disabled={disabled || !canReset(key, items)}
      onClick={() =>
        reset(
          [key],
          items.map((item) => item.clip.id),
        )
      }
    />
  );

  // ── Position ──
  const posX = shared(targets, (item) => num(visualOf(item).position.value.x, 0), 0);
  const posY = shared(targets, (item) => num(visualOf(item).position.value.y, 0), 0);
  // One value goes to every clip: the other axis is the first clip's.
  const sendPosition = (value: Vec2, phase: EditPhase) => set({ property: "position", value }, phase);

  // ── Scale ──
  const scaleX = shared(targets, (item) => num(visualOf(item).scale.value.x, 1), 1);
  const scaleY = shared(targets, (item) => num(visualOf(item).scale.value.y, 1), 1);
  const scale = { x: scaleX.value, y: scaleY.value };
  const sendScale =
    (axis: "x" | "y"): GestureSender<number> =>
    (value, phase) =>
      set({ property: "scale", value: scaleWith(scale, axis, value, aspectLocked) }, phase);
  const lockButton = (
    <Button
      size="icon-xs"
      variant="ghost"
      aria-label={t.inspector.transform.lockAspect}
      title={t.inspector.transform.lockAspect}
      aria-pressed={aspectLocked}
      onClick={() => setAspectLocked((locked) => !locked)}
    >
      {aspectLocked ? <Link2 aria-hidden /> : <Link2Off aria-hidden />}
    </Button>
  );
  const scaleField = (axis: "x" | "y", label: string, actions?: ReactNode) => {
    const value = axis === "x" ? scaleX : scaleY;
    return (
      <SliderField
        label={label}
        value={value.value}
        mixed={value.mixed || (aspectLocked && scaleY.mixed)}
        disabled={disabled}
        min={0}
        max={SCALE_SLIDER_MAX}
        toSlider={scaleToSlider}
        // A dragged magnitude keeps the axis mirrored (a negative scale) or not.
        fromSlider={(position) => withSignOf(sliderToScale(position), value.value)}
        format={formatScale}
        parse={parseScale}
        unit={t.inspector.units.percent}
        actions={actions}
        send={sendScale(axis)}
      />
    );
  };

  // ── Rotation, opacity, flip ──
  const rotation = shared(targets, (item) => num(visualOf(item).rotation.value, 0), 0);
  const sendRotation = (value: number, phase: EditPhase) => set({ property: "rotation", value }, phase);
  const opacity = shared(targets, (item) => num(visualOf(item).opacity.value, 1), 1);
  const sendOpacity = (value: number, phase: EditPhase) => set({ property: "opacity", value }, phase);
  const flipH = shared(targets, (item) => visualOf(item).flip.horizontal, false);
  const flipV = shared(targets, (item) => visualOf(item).flip.vertical, false);
  const flip: Flip = { horizontal: flipH.value, vertical: flipV.value };
  const sendFlip = (value: Flip, phase: EditPhase) => set({ property: "flip", value }, phase);

  return (
    <>
      <FieldGroup label={t.inspector.transform.position} actions={resetButton("position")}>
        <div className="grid grid-cols-2 gap-2">
          <AxisField axis={t.inspector.transform.axisX}>
            <NumberField
              aria-label={t.inspector.transform.positionX}
              className="w-auto flex-1"
              value={posX.value}
              mixed={posX.mixed}
              disabled={disabled}
              format={(x) => formatPosition(x, width)}
              parse={(text) => parsePosition(text, width)}
              unit={t.inspector.units.pixels}
              onCommit={(x) => commitOnce(sendPosition, { x, y: posY.value })}
            />
          </AxisField>
          <AxisField axis={t.inspector.transform.axisY}>
            <NumberField
              aria-label={t.inspector.transform.positionY}
              className="w-auto flex-1"
              value={posY.value}
              mixed={posY.mixed}
              disabled={disabled}
              format={(y) => formatPosition(y, height)}
              parse={(text) => parsePosition(text, height)}
              unit={t.inspector.units.pixels}
              onCommit={(y) => commitOnce(sendPosition, { x: posX.value, y })}
            />
          </AxisField>
        </div>
      </FieldGroup>

      {aspectLocked ? (
        scaleField(
          "x",
          t.inspector.transform.scale,
          <>
            {lockButton}
            {resetButton("scale")}
          </>,
        )
      ) : (
        <>
          {scaleField(
            "x",
            t.inspector.transform.scaleWidth,
            <>
              {lockButton}
              {resetButton("scale")}
            </>,
          )}
          {scaleField("y", t.inspector.transform.scaleHeight)}
        </>
      )}

      <SliderField
        label={t.inspector.transform.rotation}
        value={rotation.value}
        mixed={rotation.mixed}
        disabled={disabled}
        min={-ROTATION_SLIDER_LIMIT}
        max={ROTATION_SLIDER_LIMIT}
        format={formatRotation}
        parse={parseRotation}
        unit={t.inspector.units.degrees}
        actions={
          <>
            <Button
              size="icon-xs"
              variant="ghost"
              aria-label={t.inspector.transform.rotate90}
              title={t.inspector.transform.rotate90}
              disabled={disabled}
              onClick={() => commitOnce(sendRotation, rotate90(rotation.value))}
            >
              <RotateCw aria-hidden />
            </Button>
            {resetButton("rotation")}
          </>
        }
        send={sendRotation}
      />

      <SliderField
        label={t.inspector.transform.opacity}
        value={opacity.value}
        mixed={opacity.mixed}
        disabled={disabled}
        min={0}
        max={100}
        toSlider={(value) => value * 100}
        fromSlider={opacityFromPercent}
        format={formatOpacity}
        parse={parseOpacity}
        unit={t.inspector.units.percent}
        actions={resetButton("opacity")}
        send={sendOpacity}
      />

      <FieldGroup label={t.inspector.transform.flip} actions={resetButton("flip")}>
        <div className="flex gap-1">
          {(
            [
              ["horizontal", flipH, FlipHorizontal2, t.inspector.transform.flipHorizontal],
              ["vertical", flipV, FlipVertical2, t.inspector.transform.flipVertical],
            ] as const
          ).map(([axis, state, Icon, label]) => (
            <Button
              key={axis}
              size="xs"
              variant={state.value && !state.mixed ? "secondary" : "outline"}
              className="flex-1"
              aria-label={label}
              title={label}
              aria-pressed={state.mixed ? "mixed" : state.value}
              disabled={disabled}
              // Mixed turns it on for every clip.
              onClick={() => commitOnce(sendFlip, flipWith(flip, axis, state.mixed || !state.value))}
            >
              <Icon aria-hidden />
            </Button>
          ))}
        </div>
      </FieldGroup>

      {pictured.length > 0 && (
        <>
          <CropFields
            items={pictured}
            clips={pictureIds}
            disabled={disabled}
            actions={resetButton("crop", pictured)}
          />
          <FitField
            items={pictured}
            clips={pictureIds}
            disabled={disabled}
            actions={resetButton("fit", pictured)}
          />
        </>
      )}

      <Button
        size="xs"
        variant="outline"
        className="self-end"
        aria-label={t.inspector.transform.resetAllLabel}
        disabled={
          disabled ||
          !VISUAL_KEYS.some((key) => canReset(key, key === "crop" || key === "fit" ? pictured : targets))
        }
        onClick={() => reset([...VISUAL_KEYS], ids)}
      >
        {t.inspector.transform.resetAll}
      </Button>
    </>
  );
}

function AxisField({ axis, children }: { axis: string; children: ReactNode }) {
  return (
    <div className="flex items-center gap-1.5">
      <span aria-hidden className="w-3 text-xs text-muted-foreground">
        {axis}
      </span>
      {children}
    </div>
  );
}

type PictureFieldProps = {
  items: readonly InspectorItem[];
  clips: ClipId[];
  disabled: boolean;
  actions: ReactNode;
};

/**
 * The display size the ratio presets compute insets from: the first clip's source, when every
 * clip's source is known and has the same shape (one inset set goes to all of them).
 */
function presetSize(items: readonly InspectorItem[]): { width: number; height: number } | null {
  const sizes = items.map(({ media }) => ({
    width: media?.displayWidth ?? 0,
    height: media?.displayHeight ?? 0,
  }));
  const [first] = sizes;
  if (!first || sizes.some((size) => !(size.width > 0 && size.height > 0))) return null;
  const ratio = first.width / first.height;
  return sizes.every((size) => sameRatio(size.width / size.height, ratio)) ? first : null;
}

function CropFields({ items, clips, disabled, actions }: PictureFieldProps) {
  const sides = Object.fromEntries(
    CROP_SIDES.map((side) => [side, shared(items, (item) => num(visualOf(item).crop.value[side], 0), 0)]),
  ) as Record<keyof CropInsets, { value: number; mixed: boolean }>;
  const crop: CropInsets = {
    left: sides.left.value,
    top: sides.top.value,
    right: sides.right.value,
    bottom: sides.bottom.value,
  };
  const mixed = CROP_SIDES.some((side) => sides[side].mixed);
  const sendCrop = sender(clips);
  const commitCrop = (value: CropInsets) =>
    commitOnce((v: CropInsets, phase) => sendCrop({ property: "crop", value: v }, phase), value);
  const size = presetSize(items);
  const active = mixed ? null : size ? activeCropPreset(crop, size.width, size.height) : null;

  return (
    <FieldGroup label={t.inspector.transform.crop} actions={actions}>
      {/* Left and right in the first column, top and bottom in the second. */}
      <div className="grid grid-cols-[auto_1fr_auto_1fr] items-center gap-x-1.5 gap-y-2">
        {CROP_SIDES.map((side) => (
          <Fragment key={side}>
            <span aria-hidden className="text-xs text-muted-foreground">
              {t.inspector.transform.cropSides[side]}
            </span>
            <NumberField
              aria-label={t.inspector.transform.cropFields[side]}
              className="w-auto min-w-0"
              value={sides[side].value}
              mixed={sides[side].mixed}
              disabled={disabled}
              format={formatCropInset}
              parse={(text) => {
                const percent = parseNumber(text);
                return percent === null ? null : num(cropWith(crop, side, percent)[side], 0);
              }}
              unit={t.inspector.units.percent}
              onCommit={(value) => commitCrop({ ...crop, [side]: value })}
            />
          </Fragment>
        ))}
      </div>
      <div role="group" aria-label={t.inspector.transform.cropRatio} className="flex gap-1">
        {CROP_PRESETS.map((preset) => {
          const on = active === preset.id;
          return (
            <Button
              key={preset.id}
              size="xs"
              variant={on ? "secondary" : "outline"}
              className="flex-1 px-1 tabular-nums"
              aria-label={t.inspector.transform.cropPresetLabels[preset.id]}
              title={t.inspector.transform.cropPresetLabels[preset.id]}
              aria-pressed={on}
              disabled={disabled || (preset.ratio !== null && !size)}
              onClick={() => commitCrop(cropForRatio(preset.ratio, size?.width ?? 0, size?.height ?? 0))}
            >
              {t.inspector.transform.cropPresets[preset.id]}
            </Button>
          );
        })}
      </div>
      {!size && <p className="text-xs text-muted-foreground">{t.inspector.transform.cropRatioUnavailable}</p>}
    </FieldGroup>
  );
}

function FitField({ items, clips, disabled, actions }: PictureFieldProps) {
  const fit = shared(items, (item) => visualOf(item).fit, "fit");
  const send = sender(clips);
  const sendFit = (value: FitMode, phase: EditPhase) => send({ property: "fit", value }, phase);
  return (
    <FieldGroup label={t.inspector.transform.fit} actions={actions}>
      <div className="flex gap-1">
        {FIT_MODES.map((mode) => {
          const on = !fit.mixed && fit.value === mode;
          return (
            <Button
              key={mode}
              size="xs"
              variant={on ? "secondary" : "outline"}
              className="flex-1"
              title={t.inspector.transform.fitHints[mode]}
              aria-pressed={on}
              disabled={disabled}
              onClick={() => commitOnce(sendFit, mode)}
            >
              {t.inspector.transform.fitModes[mode]}
            </Button>
          );
        })}
      </div>
    </FieldGroup>
  );
}
