/**
 * Inspector → Transform (F1.70–F1.75, F1.84, F1.85): position in canvas pixels, scale in percent
 * with an aspect lock, rotation with "Rotate 90°", opacity, flip, crop with ratio presets and the
 * fit mode, each with its own reset, plus "Reset all". Every value comes from the model; a slider
 * drag is one gesture (`setClipProperty` with phases), a typed value, toggle or preset one commit.
 * A field edits only its own component on each selected clip (the field variants of
 * `PropertyValue`: `positionX`, `scaleX`, `cropLeft`, `flipHorizontal`, `rotateBy`, ...), so clips
 * that differ keep their other components. Crop handles in the preview are task 0360.
 */
import { FlipHorizontal2, FlipVertical2, Link2, Link2Off, RotateCw } from "lucide-react";
import { Fragment, type ReactNode, use, useState } from "react";

import {
  type ClipId,
  commands,
  type CropInsets,
  type EditPhase,
  type FitMode,
  type PropertyValue,
} from "@/bindings";
import { Button } from "@/components/ui/button";
import { NativeSelect } from "@/components/ui/native-select";
import { setBlendMode } from "@/features/compositing/compositingActions";
import { t } from "@/i18n";
import { beginGesture, type GestureSender } from "@/ipc/gesture";
import { run } from "@/stores/appStore";

import {
  AnimationContext,
  displayVisual,
  KeyframeButton,
  propertySender,
  useKeyframeToggle,
} from "./animation";
import { FieldGroup, NumberField, ResetButton, SliderField } from "./fields";
import { FollowRow } from "./FollowRow";
import { anyLocked, hasPicture, type InspectorItem, type SectionProps, shared } from "./sections";
import {
  activeCropPreset,
  BLEND_MODES,
  CROP_PRESETS,
  CROP_SIDES,
  cropForRatio,
  cropInsetFromPercent,
  DEFAULT_VISUAL,
  FIT_MODES,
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
  ROTATION_SLIDER_LIMIT,
  sameRatio,
  SCALE_SLIDER_MAX,
  scaleToSlider,
  sliderToScale,
  VISUAL_KEYS,
  type VisualKey,
  withSignOf,
} from "./transformValues";
import { parseNumber } from "./values";

/**
 * A clip's visual properties as the fields show them: keyframed ones evaluated at the playhead
 * (`evaluateClip`, task 0520), the others as stored.
 */
function useVisualOf() {
  const { values } = use(AnimationContext);
  return (item: InspectorItem) =>
    displayVisual(item.clip.visual ?? DEFAULT_VISUAL, values.get(item.clip.id)?.visual);
}

/** A typed value, toggle or preset: one commit, one history entry. */
function commitOnce<V>(send: GestureSender<V>, value: V) {
  void beginGesture(send).commit(value);
}

export function TransformSection({ targets, project }: SectionProps) {
  const visualOf = useVisualOf();
  // Keyframed properties take edits at the playhead only while it is over every animated clip.
  const positionKeys = useKeyframeToggle(targets, "position");
  const scaleKeys = useKeyframeToggle(targets, "scale");
  const rotationKeys = useKeyframeToggle(targets, "rotation");
  const opacityKeys = useKeyframeToggle(targets, "opacity");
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
  const disabled = anyLocked(targets);
  const { width, height } = project.settings;
  const set = propertySender(targets);
  const keyframeButton = (property: "position" | "scale" | "rotation" | "opacity", label: string) => (
    <KeyframeButton items={targets} property={property} label={label} disabled={disabled} />
  );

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
  // Each clip keeps its own other axis.
  const sendPositionX = (value: number, phase: EditPhase) => set({ property: "positionX", value }, phase);
  const sendPositionY = (value: number, phase: EditPhase) => set({ property: "positionY", value }, phase);

  // ── Scale ──
  const scaleX = shared(targets, (item) => num(visualOf(item).scale.value.x, 1), 1);
  const scaleY = shared(targets, (item) => num(visualOf(item).scale.value.y, 1), 1);
  // Unlocked, each clip keeps its own other axis. Locked (the one field drives x), each clip's y
  // follows its own ratio; Rust clamps the derived axis.
  const sendScale =
    (axis: "x" | "y"): GestureSender<number> =>
    (value, phase) =>
      set(
        aspectLocked
          ? { property: "scaleXKeepRatio", value }
          : { property: axis === "x" ? "scaleX" : "scaleY", value },
        phase,
      );
  const lockButton = (
    <Button
      size="icon-xs"
      variant="ghost"
      aria-label={t.inspector.transform.lockAspect}
      title={t.inspector.transform.lockAspect}
      aria-pressed={aspectLocked}
      data-testid="inspector-scale-lock"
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
        disabled={disabled || scaleKeys.outside}
        min={0}
        max={SCALE_SLIDER_MAX}
        toSlider={scaleToSlider}
        // A dragged magnitude keeps the axis mirrored (a negative scale) or not, as the first clip.
        fromSlider={(position) => withSignOf(sliderToScale(position), value.value)}
        format={formatScale}
        parse={parseScale}
        unit={t.inspector.units.percent}
        actions={actions}
        send={sendScale(axis)}
        testId={`inspector-scale-${axis}`}
      />
    );
  };

  // ── Rotation, opacity, flip ──
  const rotation = shared(targets, (item) => num(visualOf(item).rotation.value, 0), 0);
  // The slider and field set one absolute angle on every clip.
  const sendRotation = (value: number, phase: EditPhase) => set({ property: "rotation", value }, phase);
  const sendRotateBy = (value: number, phase: EditPhase) => set({ property: "rotateBy", value }, phase);
  const opacity = shared(targets, (item) => num(visualOf(item).opacity.value, 1), 1);
  const sendOpacity = (value: number, phase: EditPhase) => set({ property: "opacity", value }, phase);
  const blend = shared(targets, (item) => item.clip.visual?.blend ?? "normal", "normal");
  const flipH = shared(targets, (item) => visualOf(item).flip.horizontal, false);
  const flipV = shared(targets, (item) => visualOf(item).flip.vertical, false);
  const sendFlip =
    (axis: "horizontal" | "vertical"): GestureSender<boolean> =>
    (value, phase) =>
      set({ property: axis === "horizontal" ? "flipHorizontal" : "flipVertical", value }, phase);

  return (
    <>
      <FieldGroup
        label={t.inspector.transform.position}
        actions={
          <>
            {keyframeButton("position", t.inspector.transform.position)}
            {resetButton("position")}
          </>
        }
      >
        <div className="grid grid-cols-2 gap-2">
          <AxisField axis={t.inspector.transform.axisX}>
            <NumberField
              aria-label={t.inspector.transform.positionX}
              className="w-auto flex-1"
              value={posX.value}
              mixed={posX.mixed}
              disabled={disabled || positionKeys.outside}
              format={(x) => formatPosition(x, width)}
              parse={(text) => parsePosition(text, width)}
              unit={t.inspector.units.pixels}
              testId="inspector-position-x"
              onCommit={(x) => commitOnce(sendPositionX, x)}
            />
          </AxisField>
          <AxisField axis={t.inspector.transform.axisY}>
            <NumberField
              aria-label={t.inspector.transform.positionY}
              className="w-auto flex-1"
              value={posY.value}
              mixed={posY.mixed}
              disabled={disabled || positionKeys.outside}
              format={(y) => formatPosition(y, height)}
              parse={(text) => parsePosition(text, height)}
              unit={t.inspector.units.pixels}
              testId="inspector-position-y"
              onCommit={(y) => commitOnce(sendPositionY, y)}
            />
          </AxisField>
        </div>
      </FieldGroup>

      {aspectLocked ? (
        scaleField(
          "x",
          t.inspector.transform.scale,
          <>
            {keyframeButton("scale", t.inspector.transform.scale)}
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
        disabled={disabled || rotationKeys.outside}
        min={-ROTATION_SLIDER_LIMIT}
        max={ROTATION_SLIDER_LIMIT}
        format={formatRotation}
        parse={parseRotation}
        unit={t.inspector.units.degrees}
        actions={
          <>
            {keyframeButton("rotation", t.inspector.transform.rotation)}
            <Button
              size="icon-xs"
              variant="ghost"
              aria-label={t.inspector.transform.rotate90}
              title={t.inspector.transform.rotate90}
              disabled={disabled || rotationKeys.outside}
              // Each clip turns from its own angle; Rust wraps past a whole turn.
              onClick={() => commitOnce(sendRotateBy, 90)}
            >
              <RotateCw aria-hidden />
            </Button>
            {resetButton("rotation")}
          </>
        }
        send={sendRotation}
        testId="inspector-rotation"
      />

      <SliderField
        label={t.inspector.transform.opacity}
        value={opacity.value}
        mixed={opacity.mixed}
        disabled={disabled || opacityKeys.outside}
        min={0}
        max={100}
        toSlider={(value) => value * 100}
        fromSlider={opacityFromPercent}
        format={formatOpacity}
        parse={parseOpacity}
        unit={t.inspector.units.percent}
        actions={
          <>
            {keyframeButton("opacity", t.inspector.transform.opacity)}
            {resetButton("opacity")}
          </>
        }
        send={sendOpacity}
        testId="inspector-opacity"
      />

      <FieldGroup label={t.inspector.transform.blend} actions={resetButton("blend")}>
        <NativeSelect
          aria-label={t.inspector.transform.blend}
          className="h-7 text-xs"
          value={blend.mixed ? "" : blend.value}
          disabled={disabled}
          data-testid="inspector-blend"
          onChange={(event) => {
            const mode = BLEND_MODES.find((m) => m === event.target.value);
            if (mode) setBlendMode(ids, mode);
          }}
        >
          {blend.mixed && <option value="">{t.inspector.mixed}</option>}
          {BLEND_MODES.map((mode) => (
            <option key={mode} value={mode}>
              {t.inspector.transform.blendModes[mode]}
            </option>
          ))}
        </NativeSelect>
      </FieldGroup>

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
              onClick={() => commitOnce(sendFlip(axis), state.mixed || !state.value)}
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
            canvas={project.settings}
            disabled={disabled}
            actions={
              <>
                <KeyframeButton
                  items={pictured}
                  property="crop"
                  label={t.inspector.transform.crop}
                  disabled={disabled}
                />
                {resetButton("crop", pictured)}
              </>
            }
          />
          <FitField items={pictured} disabled={disabled} actions={resetButton("fit", pictured)} />
        </>
      )}

      {targets.length === 1 && targets[0] && <FollowRow item={targets[0]} project={project} />}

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
  disabled: boolean;
  actions: ReactNode;
};

/**
 * The display size the ratio presets compute insets from: the first clip's source, when every
 * clip's source is known and has the same shape (one inset set goes to all of them).
 */
function presetSize(
  items: readonly InspectorItem[],
  canvas: { width: number; height: number },
): { width: number; height: number } | null {
  const sizes = items.map(({ clip, media }) =>
    // A compound clip's picture is the canvas.
    clip.source.kind === "compound"
      ? canvas
      : { width: media?.displayWidth ?? 0, height: media?.displayHeight ?? 0 },
  );
  const [first] = sizes;
  if (!first || sizes.some((size) => !(size.width > 0 && size.height > 0))) return null;
  const ratio = first.width / first.height;
  return sizes.every((size) => sameRatio(size.width / size.height, ratio)) ? first : null;
}

const CROP_PROPERTY = {
  left: "cropLeft",
  top: "cropTop",
  right: "cropRight",
  bottom: "cropBottom",
} as const satisfies Record<keyof CropInsets, PropertyValue["property"]>;

function CropFields({
  items,
  canvas,
  disabled: locked,
  actions,
}: PictureFieldProps & { canvas: { width: number; height: number } }) {
  const visualOf = useVisualOf();
  const cropKeys = useKeyframeToggle(items, "crop");
  const disabled = locked || cropKeys.outside;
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
  const sendCrop = propertySender(items);
  // A preset sets the whole crop on every clip.
  const commitCrop = (value: CropInsets) =>
    commitOnce((v: CropInsets, phase) => sendCrop({ property: "crop", value: v }, phase), value);
  // A typed inset sets that edge only; Rust clamps it per clip against the opposite inset.
  const commitInset = (side: keyof CropInsets, value: number) =>
    commitOnce((v: number, phase) => sendCrop({ property: CROP_PROPERTY[side], value: v }, phase), value);
  const size = presetSize(items, canvas);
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
                return percent === null ? null : cropInsetFromPercent(percent);
              }}
              unit={t.inspector.units.percent}
              onCommit={(value) => commitInset(side, value)}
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

function FitField({ items, disabled, actions }: PictureFieldProps) {
  const fit = shared(items, (item) => (item.clip.visual ?? DEFAULT_VISUAL).fit, "fit");
  const send = propertySender(items);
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
