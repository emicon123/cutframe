/**
 * Inspector → the style of the selected titles (F2.04-F2.12; design `text.md` §2): Font, Paragraph
 * and the switchable Gradient, Stroke, Shadow, Background and Glow sections. Every value comes
 * from the model (`ClipSource.text.style`); one `setTextStyle` call edits every selected title.
 * Sliders are gestures, toggles, selects and typed values one commit. Sub-styles are sent whole:
 * the primary (first selected) title's sub-style with the edited field changed (§3.1).
 */
import { AlignCenter, AlignLeft, AlignRight, Bold, Italic, Underline } from "lucide-react";
import type { ReactNode } from "react";
import { useStore } from "zustand";

import {
  type ClipId,
  commands,
  type EditPhase,
  type Rgba8,
  type TextAlign,
  type TextCase,
  type TextStyle,
  type TextStyleValue,
} from "@/bindings";
import { Button } from "@/components/ui/button";
import { NativeSelect } from "@/components/ui/native-select";
import { applyCaptionStyle } from "@/features/captions/captionActions";
import { styleTargets } from "@/features/captions/captions";
import { setApplyToAll, useCaptionStore } from "@/features/captions/captionStore";
import { CAPTION_PRESETS, presetOf } from "@/features/captions/presets";
import { FontPicker } from "@/features/text/FontPicker";
import {
  alphaOf,
  BOLD_WEIGHT,
  formatScaled,
  gradientValue,
  isBold,
  parseScaled,
  primaryOf,
  REGULAR_WEIGHT,
  type Scaled,
  SIZE_SLIDER_MAX,
  type SubStyleKey,
  subStyleValue,
  TEXT_RANGES,
  withAlpha,
} from "@/features/text/textStyle";
import { t } from "@/i18n";
import { beginGesture, type GestureSender } from "@/ipc/gesture";
import { cn } from "@/lib/utils";
import { selectionStore } from "@/stores/selectionStore";

import { CheckField, ColorField, SliderField } from "./fields";
import {
  anyLocked,
  type InspectorItem,
  type SectionProps,
  shared,
  type Shared,
  textStyleOf,
} from "./sections";
import { num } from "./transformValues";

const CASES: readonly TextCase[] = ["asTyped", "upper", "lower", "title"];
const ALIGNS: readonly { align: TextAlign; Icon: typeof AlignLeft }[] = [
  { align: "left", Icon: AlignLeft },
  { align: "center", Icon: AlignCenter },
  { align: "right", Icon: AlignRight },
];

/**
 * Every section's titles, the ids a style edit goes to and the primary title's style. With *Apply
 * to all captions on this track* on, an edit of a caption goes to every caption of its track
 * (F3.03): still one `setTextStyle` call, one history entry.
 */
function useTitles(targets: readonly InspectorItem[]) {
  const selection = useStore(selectionStore, (s) => s.clips);
  const applyToAll = useCaptionStore((s) => s.applyToAll);
  const titles = targets.filter((item) => textStyleOf(item) !== null);
  const ids: ClipId[] = styleTargets(titles, applyToAll);
  const primaryItem = primaryOf(titles, selection);
  const primary = primaryItem ? textStyleOf(primaryItem) : null;
  const send: GestureSender<TextStyleValue> = (value, phase: EditPhase) =>
    commands.setTextStyle(ids, value, phase);
  /** A value shared by the titles; `fallback` only for an empty selection. */
  const value = <T,>(get: (style: TextStyle) => T, fallback: T): Shared<T> =>
    shared(
      titles,
      (item) => {
        const style = textStyleOf(item);
        return style ? get(style) : fallback;
      },
      fallback,
    );
  return { primary, send, value, ids, disabled: anyLocked(titles) };
}

/** A toggle, select or typed value: one commit, one history entry. */
const commitOnce = (send: GestureSender<TextStyleValue>, value: TextStyleValue) =>
  void beginGesture(send).commit(value);

// ── Shared controls ───────────────────────────────────────────────────────────────────────────

/** A slider + number field over a model number shown scaled (pixels, percent, degrees). */
function ScaledSlider({
  label,
  value,
  disabled,
  scaled,
  sliderMax,
  unit,
  send,
  testId,
}: {
  label: string;
  value: Shared<number>;
  disabled: boolean;
  scaled: Scaled;
  /** Where the slider ends when smaller than the range's end (typed values may go further). */
  sliderMax?: number;
  unit: string;
  send: GestureSender<number>;
  testId?: string;
}) {
  const [min, max] = scaled.range;
  const step = 10 ** -scaled.digits;
  return (
    <SliderField
      label={label}
      value={value.value}
      mixed={value.mixed}
      disabled={disabled}
      min={min * scaled.scale}
      max={(sliderMax ?? max) * scaled.scale}
      step={step}
      toSlider={(model) => model * scaled.scale}
      fromSlider={(position) => Math.min(max, Math.max(min, position / scaled.scale))}
      format={(model) => formatScaled(model, scaled)}
      parse={(text) => parseScaled(text, scaled)}
      unit={unit}
      send={send}
      testId={testId}
    />
  );
}

/** A colour with its opacity (the alpha of `Rgba8`, design `text.md` decisions). */
function ColorOpacity({
  labels,
  color,
  disabled,
  send,
  testId,
}: {
  labels: { color: string; colorHex: string; opacity: string };
  color: Shared<Rgba8>;
  disabled: boolean;
  send: GestureSender<Rgba8>;
  /** Prefix of the fields' `data-testid`s: `<testId>-color` and `<testId>-opacity`. */
  testId?: string;
}) {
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

function ToggleButton({
  label,
  pressed,
  mixed,
  disabled,
  onClick,
  children,
  testId,
}: {
  label: string;
  pressed: boolean;
  mixed: boolean;
  disabled: boolean;
  onClick: () => void;
  children: ReactNode;
  testId?: string;
}) {
  const on = pressed && !mixed;
  return (
    <Button
      size="icon-sm"
      variant={on ? "secondary" : "ghost"}
      aria-label={label}
      title={label}
      aria-pressed={mixed ? "mixed" : on}
      data-testid={testId}
      className={cn(on && "text-primary")}
      disabled={disabled}
      onClick={onClick}
    >
      {children}
    </Button>
  );
}

/** Percent of 1 (opacity, fractions of the canvas width). */
const PERCENT_OF_ONE: Scaled = { scale: 100, digits: 0, range: [0, 1] };
const em = (range: readonly [number, number]): Scaled => ({ scale: 100, digits: 0, range });
const DEGREES: Scaled = { scale: 1, digits: 0, range: TEXT_RANGES.angle };

// ── Font ──────────────────────────────────────────────────────────────────────────────────────

export function FontSection({ targets, project }: SectionProps) {
  const { primary, send, value, disabled } = useTitles(targets);
  if (!primary) return null;
  const tf = t.inspector.text.font;
  const family = value((s) => s.font.family, primary.font.family);
  const bold = value(isBold, false);
  const italic = value((s) => s.font.italic, false);
  const underline = value((s) => s.underline, false);
  const textCase = value((s) => s.case, primary.case);
  const size = value((s) => num(s.size, 0.08), 0.08);
  const color = value((s) => s.fill.color, primary.fill.color);
  const pixels: Scaled = { scale: project.settings.height, digits: 0, range: TEXT_RANGES.size };

  return (
    <>
      <FontPicker
        family={family.value}
        mixed={family.mixed}
        disabled={disabled}
        onPick={(picked) => commitOnce(send, { key: "fontFamily", value: picked })}
      />
      <ScaledSlider
        label={tf.size}
        value={size}
        disabled={disabled}
        scaled={pixels}
        sliderMax={SIZE_SLIDER_MAX}
        unit={t.inspector.units.pixels}
        send={(next, phase) => send({ key: "size", value: next }, phase)}
        testId="inspector-text-size"
      />
      <ColorOpacity
        labels={tf}
        color={color}
        disabled={disabled}
        send={(next, phase) => send(subStyleValue(primary, "fill", "color", next), phase)}
        testId="inspector-text-fill"
      />
      <div className="flex items-center justify-between gap-2">
        <div role="group" aria-label={tf.style} className="flex gap-1">
          <ToggleButton
            testId="inspector-text-bold"
            label={tf.bold}
            pressed={bold.value}
            mixed={bold.mixed}
            disabled={disabled}
            onClick={() =>
              commitOnce(send, {
                key: "weight",
                value: bold.value && !bold.mixed ? REGULAR_WEIGHT : BOLD_WEIGHT,
              })
            }
          >
            <Bold aria-hidden />
          </ToggleButton>
          <ToggleButton
            testId="inspector-text-italic"
            label={tf.italic}
            pressed={italic.value}
            mixed={italic.mixed}
            disabled={disabled}
            onClick={() => commitOnce(send, { key: "italic", value: italic.mixed || !italic.value })}
          >
            <Italic aria-hidden />
          </ToggleButton>
          <ToggleButton
            testId="inspector-text-underline"
            label={tf.underline}
            pressed={underline.value}
            mixed={underline.mixed}
            disabled={disabled}
            onClick={() => commitOnce(send, { key: "underline", value: underline.mixed || !underline.value })}
          >
            <Underline aria-hidden />
          </ToggleButton>
        </div>
        <NativeSelect
          aria-label={tf.case}
          className="h-7 w-auto min-w-0 flex-1 px-2 text-xs"
          value={textCase.mixed ? "" : textCase.value}
          disabled={disabled}
          onChange={(event) => {
            const picked = CASES.find((c) => c === event.target.value);
            if (picked) commitOnce(send, { key: "case", value: picked });
          }}
        >
          {textCase.mixed && <option value="">{t.inspector.mixed}</option>}
          {CASES.map((c) => (
            <option key={c} value={c}>
              {tf.cases[c]}
            </option>
          ))}
        </NativeSelect>
      </div>
    </>
  );
}

// ── Paragraph ─────────────────────────────────────────────────────────────────────────────────

export function ParagraphSection({ targets }: SectionProps) {
  const { primary, send, value, disabled } = useTitles(targets);
  if (!primary) return null;
  const tp = t.inspector.text.paragraph;
  const align = value((s) => s.align, primary.align);
  const letterSpacing = value((s) => num(s.letterSpacing, 0), 0);
  const lineSpacing = value((s) => num(s.lineSpacing, 1.2), 1.2);
  const wrap = value((s) => s.wrap, false);
  const wrapWidth = value((s) => num(s.wrapWidth, 0.9), 0.9);

  return (
    <>
      <div role="group" aria-label={tp.align} className="flex gap-1">
        {ALIGNS.map(({ align: a, Icon }) => (
          <ToggleButton
            key={a}
            label={tp.aligns[a]}
            pressed={align.value === a}
            mixed={align.mixed}
            disabled={disabled}
            onClick={() => {
              if (align.mixed || align.value !== a) commitOnce(send, { key: "align", value: a });
            }}
          >
            <Icon aria-hidden />
          </ToggleButton>
        ))}
      </div>
      <ScaledSlider
        label={tp.letterSpacing}
        value={letterSpacing}
        disabled={disabled}
        scaled={em(TEXT_RANGES.letterSpacing)}
        unit={t.inspector.units.percent}
        send={(next, phase) => send({ key: "letterSpacing", value: next }, phase)}
      />
      <ScaledSlider
        label={tp.lineSpacing}
        value={lineSpacing}
        disabled={disabled}
        scaled={{ scale: 1, digits: 2, range: TEXT_RANGES.lineSpacing }}
        unit={t.inspector.units.factor}
        send={(next, phase) => send({ key: "lineSpacing", value: next }, phase)}
      />
      <CheckField
        label={tp.wrap}
        checked={wrap.value}
        mixed={wrap.mixed}
        disabled={disabled}
        onChange={(checked) => commitOnce(send, { key: "wrap", value: checked })}
      />
      {(wrap.value || wrap.mixed) && (
        <ScaledSlider
          label={tp.wrapWidth}
          value={wrapWidth}
          disabled={disabled}
          scaled={{ scale: 100, digits: 0, range: TEXT_RANGES.wrapWidth }}
          unit={t.inspector.units.percent}
          send={(next, phase) => send({ key: "wrapWidth", value: next }, phase)}
        />
      )}
    </>
  );
}

// ── Switchable effects ────────────────────────────────────────────────────────────────────────

/** The on/off switch of a sub-style; its fields show while it is on for any selected title. */
function EffectSwitch({
  label,
  enabled,
  disabled,
  onChange,
  children,
}: {
  label: string;
  enabled: Shared<boolean>;
  disabled: boolean;
  onChange: (on: boolean) => void;
  children: ReactNode;
}) {
  return (
    <>
      <CheckField
        label={label}
        checked={enabled.value}
        mixed={enabled.mixed}
        disabled={disabled}
        onChange={onChange}
      />
      {(enabled.value || enabled.mixed) && children}
    </>
  );
}

export function GradientSection({ targets }: SectionProps) {
  const { primary, send, value, disabled } = useTitles(targets);
  if (!primary) return null;
  const tg = t.inspector.text.gradient;
  const enabled = value((s) => s.fill.gradient.enabled, false);
  const to = value((s) => s.fill.gradient.to, primary.fill.gradient.to);
  const angle = value((s) => num(s.fill.gradient.angle, 90), 90);
  return (
    <EffectSwitch
      label={tg.enabled}
      enabled={enabled}
      disabled={disabled}
      onChange={(on) => commitOnce(send, gradientValue(primary, "enabled", on))}
    >
      <ColorOpacity
        labels={tg}
        color={to}
        disabled={disabled}
        send={(next, phase) => send(gradientValue(primary, "to", next), phase)}
      />
      <ScaledSlider
        label={tg.angle}
        value={angle}
        disabled={disabled}
        scaled={DEGREES}
        unit={t.inspector.units.degrees}
        send={(next, phase) => send(gradientValue(primary, "angle", next), phase)}
      />
    </EffectSwitch>
  );
}

/** The parts every switchable sub-style shares: the switch and the colour with opacity. */
function useEffectStyle<K extends Exclude<SubStyleKey, "fill">>(targets: readonly InspectorItem[], key: K) {
  const titles = useTitles(targets);
  const { primary, send, value } = titles;
  const enabled = value((s) => s[key].enabled, false);
  const color = value((s) => s[key].color, primary?.[key].color ?? "#000000ff");
  const sendField =
    <F extends keyof TextStyle[K]>(field: F) =>
    (next: TextStyle[K][F], phase: EditPhase) =>
      primary ? send(subStyleValue(primary, key, field, next), phase) : Promise.resolve();
  return { ...titles, enabled, color, sendField };
}

export function StrokeSection({ targets }: SectionProps) {
  const { primary, value, disabled, enabled, color, sendField, send } = useEffectStyle(targets, "stroke");
  if (!primary) return null;
  const ts = t.inspector.text.stroke;
  const width = value((s) => num(s.stroke.width, 0.08), 0.08);
  return (
    <EffectSwitch
      label={ts.enabled}
      enabled={enabled}
      disabled={disabled}
      onChange={(on) => commitOnce(send, subStyleValue(primary, "stroke", "enabled", on))}
    >
      <ColorOpacity labels={ts} color={color} disabled={disabled} send={sendField("color")} />
      <ScaledSlider
        label={ts.width}
        value={width}
        disabled={disabled}
        scaled={em(TEXT_RANGES.strokeWidth)}
        unit={t.inspector.units.percent}
        send={sendField("width")}
      />
    </EffectSwitch>
  );
}

export function ShadowSection({ targets }: SectionProps) {
  const { primary, value, disabled, enabled, color, sendField, send } = useEffectStyle(targets, "shadow");
  if (!primary) return null;
  const ts = t.inspector.text.shadow;
  const blur = value((s) => num(s.shadow.blur, 0), 0);
  const distance = value((s) => num(s.shadow.distance, 0), 0);
  const angle = value((s) => num(s.shadow.angle, 45), 45);
  return (
    <EffectSwitch
      label={ts.enabled}
      enabled={enabled}
      disabled={disabled}
      onChange={(on) => commitOnce(send, subStyleValue(primary, "shadow", "enabled", on))}
    >
      <ColorOpacity labels={ts} color={color} disabled={disabled} send={sendField("color")} />
      <ScaledSlider
        label={ts.blur}
        value={blur}
        disabled={disabled}
        scaled={em(TEXT_RANGES.shadowLength)}
        unit={t.inspector.units.percent}
        send={sendField("blur")}
      />
      <ScaledSlider
        label={ts.distance}
        value={distance}
        disabled={disabled}
        scaled={em(TEXT_RANGES.shadowLength)}
        unit={t.inspector.units.percent}
        send={sendField("distance")}
      />
      <ScaledSlider
        label={ts.angle}
        value={angle}
        disabled={disabled}
        scaled={DEGREES}
        unit={t.inspector.units.degrees}
        send={sendField("angle")}
      />
    </EffectSwitch>
  );
}

export function BackgroundSection({ targets }: SectionProps) {
  const { primary, value, disabled, enabled, color, sendField, send } = useEffectStyle(targets, "background");
  if (!primary) return null;
  const tb = t.inspector.text.background;
  const padding = value((s) => num(s.background.padding, 0), 0);
  const radius = value((s) => num(s.background.cornerRadius, 0), 0);
  return (
    <EffectSwitch
      label={tb.enabled}
      enabled={enabled}
      disabled={disabled}
      onChange={(on) => commitOnce(send, subStyleValue(primary, "background", "enabled", on))}
    >
      <ColorOpacity labels={tb} color={color} disabled={disabled} send={sendField("color")} />
      <ScaledSlider
        label={tb.padding}
        value={padding}
        disabled={disabled}
        scaled={em(TEXT_RANGES.backgroundLength)}
        unit={t.inspector.units.percent}
        send={sendField("padding")}
      />
      <ScaledSlider
        label={tb.cornerRadius}
        value={radius}
        disabled={disabled}
        scaled={em(TEXT_RANGES.backgroundLength)}
        unit={t.inspector.units.percent}
        send={sendField("cornerRadius")}
      />
    </EffectSwitch>
  );
}

export function GlowSection({ targets }: SectionProps) {
  const { primary, value, disabled, enabled, color, sendField, send } = useEffectStyle(targets, "glow");
  if (!primary) return null;
  const tg = t.inspector.text.glow;
  const radius = value((s) => num(s.glow.radius, 0.3), 0.3);
  return (
    <EffectSwitch
      label={tg.enabled}
      enabled={enabled}
      disabled={disabled}
      onChange={(on) => commitOnce(send, subStyleValue(primary, "glow", "enabled", on))}
    >
      <ColorOpacity labels={tg} color={color} disabled={disabled} send={sendField("color")} />
      <ScaledSlider
        label={tg.radius}
        value={radius}
        disabled={disabled}
        scaled={em(TEXT_RANGES.glowRadius)}
        unit={t.inspector.units.percent}
        send={sendField("radius")}
      />
    </EffectSwitch>
  );
}

// ── Captions (F3.03, F3.04) ───────────────────────────────────────────────────────────────────

/** *Apply to all captions on this track* and the caption style presets (design `captions.md` §2). */
export function CaptionStyleSection({ targets }: SectionProps) {
  const { primary, ids, disabled } = useTitles(targets);
  const applyToAll = useCaptionStore((s) => s.applyToAll);
  if (!primary) return null;
  const tc = t.captions;
  const active = presetOf(primary);
  return (
    <>
      <CheckField label={tc.inspector.applyToAll} checked={applyToAll} onChange={setApplyToAll} />
      <div role="group" aria-label={tc.presets.label} className="flex flex-wrap gap-1">
        {CAPTION_PRESETS.map((preset) => {
          const name = tc.presets.names[preset.id];
          return (
            <Button
              key={preset.id}
              size="xs"
              variant={active === preset.id ? "secondary" : "outline"}
              aria-label={tc.presets.apply(name)}
              aria-pressed={active === preset.id}
              title={tc.presets.apply(name)}
              disabled={disabled}
              onClick={() => applyCaptionStyle(ids, preset.style)}
            >
              {name}
            </Button>
          );
        })}
      </div>
    </>
  );
}

/** The karaoke highlight of the spoken word (F3.04): a switch, the word colour and its box. */
export function HighlightSection({ targets }: SectionProps) {
  const { primary, send, value, disabled } = useTitles(targets);
  if (!primary) return null;
  const th = t.captions.highlight;
  const highlight = primary.highlight;
  const field =
    <F extends keyof TextStyle["highlight"]>(key: F) =>
    (next: TextStyle["highlight"][F], phase: EditPhase) =>
      send({ key: "highlight", value: { ...highlight, [key]: next } }, phase);
  const enabled = value((s) => s.highlight.enabled, false);
  const color = value((s) => s.highlight.color, highlight.color);
  const box = value((s) => s.highlight.boxEnabled, false);
  const boxColor = value((s) => s.highlight.boxColor, highlight.boxColor);
  const timed = targets.some((item) => item.clip.source.kind === "text" && item.clip.source.words.length > 0);
  return (
    <>
      <EffectSwitch
        label={th.enabled}
        enabled={enabled}
        disabled={disabled}
        onChange={(on) => commitOnce(send, { key: "highlight", value: { ...highlight, enabled: on } })}
      >
        <ColorOpacity labels={th} color={color} disabled={disabled} send={field("color")} />
        <EffectSwitch
          label={th.box}
          enabled={box}
          disabled={disabled}
          onChange={(on) => commitOnce(send, { key: "highlight", value: { ...highlight, boxEnabled: on } })}
        >
          <ColorOpacity
            labels={{ color: th.boxColor, colorHex: th.boxColorHex, opacity: th.boxOpacity }}
            color={boxColor}
            disabled={disabled}
            send={field("boxColor")}
          />
        </EffectSwitch>
      </EffectSwitch>
      {!timed && <p className="text-xs text-muted-foreground">{th.noWords}</p>}
    </>
  );
}
