/**
 * Shared inspector controls (clip-speed-audio design §6; task 0350's Transform section uses them
 * too): a slider with a number field, a number field alone and a check box. Every value comes from
 * the model; a drag shows Rust's in-progress state (ADR-0006), never a local copy.
 */
import { RotateCcw } from "lucide-react";
import { type ReactNode, useEffect, useEffectEvent, useId, useRef, useState } from "react";

import type { Rgba8 } from "@/bindings";

import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Slider } from "@/components/ui/slider";
import { t } from "@/i18n";
import { beginGesture, type GestureSender } from "@/ipc/gesture";
import { cn } from "@/lib/utils";

import { createColorGesture } from "./colorGesture";
import type { Shared } from "./sections";
import { createSliderGesture } from "./sliderGesture";
import {
  alphaOf,
  colorFromInput,
  colorToInput,
  formatColor,
  formatScaled,
  parseColor,
  parseScaled,
  type Scaled,
  withAlpha,
} from "./transformValues";

const identity = (value: number) => value;

export type SliderFieldProps = {
  label: string;
  /** The model value (the first edited clip's when `mixed`). */
  value: number;
  /** The edited clips have different values: the field shows "Mixed". */
  mixed?: boolean;
  disabled?: boolean;
  /** Slider range and step, in slider positions. */
  min: number;
  max: number;
  step?: number;
  /** Model value ↔ slider position, e.g. a logarithmic scale. Identity by default. */
  toSlider?: (value: number) => number;
  fromSlider?: (position: number) => number;
  /** The number field's text for a model value, and typed text → model value (`null`: invalid). */
  format: (value: number) => string;
  parse: (text: string) => number | null;
  unit: string;
  /** Shown right of the label, e.g. the dB readout of a volume. */
  readout?: string;
  /** Small controls at the end of the label row, e.g. a reset button. */
  actions?: ReactNode;
  /** Sends one absolute model value with a phase: dragging is a gesture, typing one commit. */
  send: GestureSender<number>;
  /** `data-testid` of the number field; the slider gets `<testId>-slider`. */
  testId?: string;
  /** A double-click on the slider resets the value (one commit), e.g. pan back to centre. */
  resetValue?: number;
};

export function SliderField({
  label,
  value,
  mixed = false,
  disabled = false,
  min,
  max,
  step = 1,
  toSlider = identity,
  fromSlider = identity,
  format,
  parse,
  unit,
  readout,
  actions,
  send,
  testId,
  resetValue,
}: SliderFieldProps) {
  const id = useId();
  const [gesture] = useState(createSliderGesture);
  // A drag still open when the section goes away (selection changed) is cancelled.
  useEffect(() => () => gesture.cancel(), [gesture]);
  const position = Math.min(max, Math.max(min, toSlider(value)));

  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex items-baseline justify-between gap-2">
        <label htmlFor={id} className="text-xs text-muted-foreground">
          {label}
        </label>
        <div className="flex items-center gap-1">
          {readout && <span className="text-xs text-muted-foreground tabular-nums">{readout}</span>}
          {actions}
        </div>
      </div>
      <div className="flex items-center gap-3">
        <Slider
          aria-label={label}
          data-testid={testId && `${testId}-slider`}
          min={min}
          max={max}
          step={step}
          value={[position]}
          disabled={disabled}
          onPointerDown={gesture.pointerDown}
          onKeyDown={gesture.keyDown}
          onPointerUp={gesture.pointerUp}
          onLostPointerCapture={gesture.cancel}
          onDoubleClick={
            resetValue === undefined || disabled
              ? undefined
              : () => {
                  if (mixed || value !== resetValue) void beginGesture(send).commit(resetValue);
                }
          }
          onValueChange={([next]) => {
            if (next !== undefined) gesture.change(fromSlider(next), send);
          }}
          onValueCommit={([next]) => {
            if (next !== undefined) gesture.commit(fromSlider(next), send);
          }}
        />
        <NumberField
          id={id}
          value={value}
          mixed={mixed}
          disabled={disabled}
          format={format}
          parse={parse}
          unit={unit}
          testId={testId}
          onCommit={(next) => void beginGesture(send).commit(next)}
        />
      </div>
    </div>
  );
}

export type ValueFieldProps<T> = {
  id?: string;
  /** Accessible name when no `<label htmlFor>` names the field. */
  "aria-label"?: string;
  /** Classes of the wrapper (its width is `w-24` by default). */
  className?: string;
  value: T;
  mixed?: boolean;
  disabled?: boolean;
  format: (value: T) => string;
  parse: (text: string) => T | null;
  /** Shown inside the field's end, e.g. "%". */
  unit?: string;
  /** The on-screen keyboard hint; `decimal` by default. */
  inputMode?: "decimal" | "text";
  /** A typed value, sent on Enter or when the field loses focus; not sent when it is unchanged. */
  onCommit: (value: T) => void;
  /** `data-testid` of the input (e2e specs). */
  testId?: string;
};

/**
 * A value typed by hand. Shows the model value until the user types; Enter or leaving the field
 * sends it, Escape restores the model value. Text `parse` rejects is dropped.
 */
export function ValueField<T>({
  id,
  "aria-label": ariaLabel,
  className,
  value,
  mixed = false,
  disabled = false,
  format,
  parse,
  unit,
  inputMode = "decimal",
  onCommit,
  testId,
}: ValueFieldProps<T>) {
  const [draft, setDraft] = useState<string | null>(null);
  // Escape blurs the field; its blur must not send the text Escape threw away.
  const discard = useRef(false);

  const commit = () => {
    const text = draft;
    setDraft(null);
    if (discard.current || text === null) {
      discard.current = false;
      return;
    }
    const next = parse(text);
    if (next !== null && (mixed || next !== value)) onCommit(next);
  };

  return (
    <div className={cn("relative w-24 shrink-0", className)}>
      <Input
        id={id}
        aria-label={ariaLabel}
        data-testid={testId}
        value={draft ?? (mixed ? "" : format(value))}
        placeholder={mixed ? t.inspector.mixed : undefined}
        inputMode={inputMode}
        disabled={disabled}
        className={cn("h-7 text-right tabular-nums", unit && (unit.length > 1 ? "pr-8" : "pr-6"))}
        onChange={(event) => setDraft(event.target.value)}
        onBlur={commit}
        onKeyDown={(event) => {
          if (event.key === "Enter") event.currentTarget.blur();
          if (event.key === "Escape") {
            discard.current = true;
            event.currentTarget.blur();
          }
        }}
      />
      {unit && (
        <span
          aria-hidden
          className="pointer-events-none absolute inset-y-0 right-2 flex items-center text-xs text-muted-foreground"
        >
          {unit}
        </span>
      )}
    </div>
  );
}

export type NumberFieldProps = ValueFieldProps<number>;

/** A number typed by hand (`ValueField` of a number). */
export function NumberField(props: NumberFieldProps) {
  return <ValueField {...props} />;
}

export type CheckFieldProps = {
  label: string;
  checked: boolean;
  /** The edited clips differ: the box shows the indeterminate state. */
  mixed?: boolean;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
  /** `data-testid` of the checkbox (e2e specs). */
  testId?: string;
};

/** An on/off property; one change is one command (a single history entry). */
export function CheckField({
  label,
  checked,
  mixed = false,
  disabled = false,
  onChange,
  testId,
}: CheckFieldProps) {
  return (
    <label className="flex items-center gap-2 has-disabled:opacity-50">
      <input
        type="checkbox"
        className="size-3.5 accent-primary focus-visible:outline-2 focus-visible:outline-ring"
        checked={checked && !mixed}
        data-testid={testId}
        ref={(element) => {
          if (element) element.indeterminate = mixed;
        }}
        disabled={disabled}
        onChange={(event) => onChange(event.target.checked)}
      />
      {label}
    </label>
  );
}

export type ResetButtonProps = {
  /** What it resets, e.g. "Reset position". */
  label: string;
  /** Nothing to reset (already at the default) or the clips are locked. */
  disabled?: boolean;
  onClick: () => void;
};

/** The small reset icon at the end of a property's label row (F1.84). */
export function ResetButton({ label, disabled = false, onClick }: ResetButtonProps) {
  return (
    <Button
      size="icon-xs"
      variant="ghost"
      aria-label={label}
      title={label}
      disabled={disabled}
      onClick={onClick}
    >
      <RotateCcw aria-hidden />
    </Button>
  );
}

export type FieldGroupProps = {
  label: string;
  actions?: ReactNode;
  children: ReactNode;
};

/** A labelled group of fields (position X and Y, the crop insets) with its label-row controls. */
export function FieldGroup({ label, actions, children }: FieldGroupProps) {
  return (
    <div role="group" aria-label={label} className="flex flex-col gap-1.5">
      <div className="flex h-6 items-center justify-between gap-2">
        <span className="text-xs text-muted-foreground">{label}</span>
        <div className="flex items-center gap-1">{actions}</div>
      </div>
      {children}
    </div>
  );
}

export type ColorFieldProps = {
  /** Accessible names of the native picker and the hex field. */
  label: string;
  hexLabel: string;
  color: Rgba8;
  mixed?: boolean;
  disabled?: boolean;
  /** The native picker keeps the alpha of `color`; a typed hex may carry its own. */
  send: GestureSender<Rgba8>;
  /** `data-testid` of the hex field; the native picker gets `<testId>-picker`. */
  testId?: string;
};

/**
 * A colour: the native picker (a gesture while it is open, `colorGesture.ts`) and a hex field
 * (one commit per typed value).
 */
export function ColorField({
  label,
  hexLabel,
  color,
  mixed = false,
  disabled = false,
  send,
  testId,
}: ColorFieldProps) {
  const [gesture] = useState(createColorGesture<Rgba8>);
  // A pick still open when the field goes away (selection changed) is cancelled.
  useEffect(() => () => gesture.cancel(), [gesture]);
  // The native `change` event (the picker closed on a new colour); React's onChange is `input`.
  const pickerRef = useRef<HTMLInputElement>(null);
  const onPicked = useEffectEvent((value: string) => gesture.change(colorFromInput(value, color), send));
  useEffect(() => {
    const element = pickerRef.current;
    if (!element) return;
    const onChange = () => onPicked(element.value);
    element.addEventListener("change", onChange);
    return () => element.removeEventListener("change", onChange);
  }, []);

  return (
    <div className="flex items-center gap-2">
      <input
        ref={pickerRef}
        type="color"
        aria-label={label}
        data-testid={testId && `${testId}-picker`}
        value={colorToInput(color)}
        disabled={disabled}
        className="h-7 w-10 shrink-0 cursor-pointer rounded-md border border-input bg-transparent focus-visible:outline-2 focus-visible:outline-ring disabled:cursor-default disabled:opacity-50"
        onChange={(event) => gesture.input(colorFromInput(event.target.value, color), send)}
        onBlur={gesture.blur}
      />
      <ValueField
        aria-label={hexLabel}
        className="w-auto flex-1"
        inputMode="text"
        value={color}
        mixed={mixed}
        disabled={disabled}
        format={formatColor}
        parse={parseColor}
        testId={testId}
        onCommit={(value) => void beginGesture(send).commit(value)}
      />
    </div>
  );
}

/** Percent of 1 (opacity, fractions of the canvas width). */
const PERCENT_OF_ONE: Scaled = { scale: 100, digits: 0, range: [0, 1] };

export type ScaledSliderProps = {
  label: string;
  value: Shared<number>;
  disabled: boolean;
  scaled: Scaled;
  /** Where the slider ends when smaller than the range's end (typed values may go further). */
  sliderMax?: number;
  unit: string;
  /** Small controls at the end of the label row, e.g. a reset button. */
  actions?: ReactNode;
  send: GestureSender<number>;
  testId?: string;
};

/** A slider + number field over a model number shown scaled (pixels, percent, degrees). */
export function ScaledSlider({ label, value, sliderMax, scaled, send, ...rest }: ScaledSliderProps) {
  const [min, max] = scaled.range;
  const step = 10 ** -scaled.digits;
  return (
    <SliderField
      label={label}
      value={value.value}
      mixed={value.mixed}
      min={min * scaled.scale}
      max={(sliderMax ?? max) * scaled.scale}
      step={step}
      toSlider={(model) => model * scaled.scale}
      fromSlider={(position) => Math.min(max, Math.max(min, position / scaled.scale))}
      format={(model) => formatScaled(model, scaled)}
      parse={(text) => parseScaled(text, scaled)}
      send={send}
      {...rest}
    />
  );
}

export type ColorOpacityProps = {
  labels: { color: string; colorHex: string; opacity: string };
  color: Shared<Rgba8>;
  disabled: boolean;
  send: GestureSender<Rgba8>;
  /** Prefix of the fields' `data-testid`s: `<testId>-color` and `<testId>-opacity`. */
  testId?: string;
};

/** A colour with its opacity (the alpha of `Rgba8`, design `text.md` decisions). */
export function ColorOpacity({ labels, color, disabled, send, testId }: ColorOpacityProps) {
  const opacity = { value: alphaOf(color.value), mixed: color.mixed };
  return (
    <>
      <ColorField
        label={labels.color}
        hexLabel={labels.colorHex}
        color={color.value}
        mixed={color.mixed}
        disabled={disabled}
        send={send}
        testId={testId && `${testId}-color`}
      />
      <ScaledSlider
        label={labels.opacity}
        value={opacity}
        disabled={disabled}
        scaled={PERCENT_OF_ONE}
        unit={t.inspector.units.percent}
        send={(alpha, phase) => send(withAlpha(color.value, alpha), phase)}
        testId={testId && `${testId}-opacity`}
      />
    </>
  );
}

export type SwitchFieldProps = {
  label: string;
  enabled: Shared<boolean>;
  disabled: boolean;
  onChange: (on: boolean) => void;
  children: ReactNode;
  /** `data-testid` of the on/off checkbox (e2e specs). */
  testId?: string;
};

/** An on/off switch; its fields show while it is on for any edited item. */
export function SwitchField({ label, enabled, disabled, onChange, children, testId }: SwitchFieldProps) {
  return (
    <>
      <CheckField
        label={label}
        checked={enabled.value}
        mixed={enabled.mixed}
        disabled={disabled}
        onChange={onChange}
        testId={testId}
      />
      {(enabled.value || enabled.mixed) && children}
    </>
  );
}
