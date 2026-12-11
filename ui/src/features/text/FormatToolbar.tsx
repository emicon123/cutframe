/**
 * The docked editor's rich-text toolbar (F2.14, design `text-advanced.md` §2, §6.1): B / I / U,
 * a colour, A− / A+ and Clear formatting on the field's selection. Every button commits the open
 * `setText` gesture first (`commitText`), then sends one `setTextSpanStyle` commit; the colour
 * picker is a gesture (`update` while it is open, `commit` when it closes, Escape cancels). The
 * buttons keep the field's focus and selection (`onMouseDown` prevents the default).
 */
import { Baseline, Bold, Italic, RemoveFormatting, Underline, AArrowDown, AArrowUp } from "lucide-react";
import {
  type FocusEvent,
  type ReactNode,
  type RefObject,
  useEffect,
  useEffectEvent,
  useRef,
  useState,
} from "react";

import {
  type ClipId,
  commands,
  type Rgba8,
  type SpanStyleValue_Deserialize,
  type TextSpan,
  type TextStyle,
} from "@/bindings";
import { Button } from "@/components/ui/button";
import { createColorGesture } from "@/features/inspector/colorGesture";
import { colorFromInput, colorToInput } from "@/features/inspector/transformValues";
import { t } from "@/i18n";
import { beginGesture, type GestureSender } from "@/ipc/gesture";
import { cn } from "@/lib/utils";

import {
  type ByteRange,
  colorAt,
  type FormatState,
  nextSizeStep,
  selectionRange,
  sizeAt,
  sizeValue,
  spanStateIn,
  type ToggleKey,
  toggleValue,
} from "./richText";

export type FormatToolbarProps = {
  clip: ClipId;
  /** The field's text (the typed draft while a `setText` gesture is open). */
  content: string;
  style: TextStyle;
  spans: readonly TextSpan[];
  /** The field's selection, UTF-16 offsets. */
  selection: { start: number; end: number };
  disabled: boolean;
  /** Commits the open `setText` gesture; formatting waits for it. */
  commitText: () => Promise<unknown>;
  /** Filled with the toggle action, for Ctrl+B / I / U in the field. */
  shortcutsRef: RefObject<((key: ToggleKey) => void) | null>;
  /** The colour picker lost focus (the dock closes when focus left it). */
  onLeave: (event: FocusEvent<HTMLInputElement>) => void;
};

const keep = (event: { preventDefault: () => void }) => event.preventDefault();

export function FormatToolbar({
  clip,
  content,
  style,
  spans,
  selection,
  disabled,
  commitText,
  shortcutsRef,
  onLeave,
}: FormatToolbarProps) {
  const tf = t.text.format;
  const range = selectionRange(content, selection.start, selection.end);
  const off = disabled || range === null;

  const send = (on: ByteRange) => (value: SpanStyleValue_Deserialize) => {
    void commitText().then(() =>
      beginGesture<SpanStyleValue_Deserialize>((v, phase) =>
        commands.setTextSpanStyle(clip, on.start, on.end, v, phase),
      ).commit(value),
    );
  };

  const states: Record<ToggleKey, FormatState> = {
    bold: range ? spanStateIn(spans, range, "bold", style) : "off",
    italic: range ? spanStateIn(spans, range, "italic", style) : "off",
    underline: range ? spanStateIn(spans, range, "underline", style) : "off",
  };
  const toggle = (key: ToggleKey) => {
    if (off) return;
    send(range)(toggleValue(states[key], key, style));
  };
  const onShortcut = useEffectEvent(toggle);
  useEffect(() => {
    shortcutsRef.current = (key) => onShortcut(key);
    return () => {
      shortcutsRef.current = null;
    };
  }, [shortcutsRef]);

  const size = range ? sizeAt(spans, range) : 1;
  const smaller = range ? nextSizeStep(size, -1) : null;
  const bigger = range ? nextSizeStep(size, 1) : null;

  return (
    <div
      role="toolbar"
      aria-label={tf.toolbar}
      className="flex items-center gap-0.5"
      data-testid="text-format-toolbar"
    >
      <ToolButton
        label={tf.bold}
        state={states.bold}
        disabled={off}
        onClick={() => toggle("bold")}
        testId="text-format-bold"
      >
        <Bold aria-hidden />
      </ToolButton>
      <ToolButton
        label={tf.italic}
        state={states.italic}
        disabled={off}
        onClick={() => toggle("italic")}
        testId="text-format-italic"
      >
        <Italic aria-hidden />
      </ToolButton>
      <ToolButton
        label={tf.underline}
        state={states.underline}
        disabled={off}
        onClick={() => toggle("underline")}
        testId="text-format-underline"
      >
        <Underline aria-hidden />
      </ToolButton>
      <SpanColor
        clip={clip}
        range={range}
        color={range ? colorAt(spans, range, style) : style.fill.color}
        disabled={off}
        commitText={commitText}
        onLeave={onLeave}
      />
      <ToolButton
        label={tf.smaller}
        disabled={off || smaller === null}
        onClick={() => {
          if (range && smaller !== null) send(range)(sizeValue(smaller));
        }}
        testId="text-format-smaller"
      >
        <AArrowDown aria-hidden />
      </ToolButton>
      <ToolButton
        label={tf.bigger}
        disabled={off || bigger === null}
        onClick={() => {
          if (range && bigger !== null) send(range)(sizeValue(bigger));
        }}
        testId="text-format-bigger"
      >
        <AArrowUp aria-hidden />
      </ToolButton>
      <ToolButton
        label={tf.clear}
        disabled={off}
        onClick={() => {
          if (range) send(range)({ key: "clear" });
        }}
        testId="text-format-clear"
      >
        <RemoveFormatting aria-hidden />
      </ToolButton>
      {range === null && <span className="ml-1 truncate text-xs text-muted-foreground">{tf.hint}</span>}
    </div>
  );
}

function ToolButton({
  label,
  state,
  disabled,
  onClick,
  children,
  testId,
}: {
  label: string;
  /** A toggle's state; plain buttons leave it out. */
  state?: FormatState;
  disabled: boolean;
  onClick: () => void;
  children: ReactNode;
  testId: string;
}) {
  const on = state === "on";
  return (
    <Button
      size="icon-xs"
      variant={on ? "secondary" : "ghost"}
      aria-label={label}
      title={label}
      aria-pressed={state === undefined ? undefined : state === "mixed" ? "mixed" : on}
      data-testid={testId}
      className={cn(on && "text-primary")}
      disabled={disabled}
      onMouseDown={keep}
      onClick={onClick}
    >
      {children}
    </Button>
  );
}

/**
 * The selection's colour: the native picker, one gesture while it is open (`colorGesture.ts`).
 * The byte range is taken when the picker is pressed, so typing cannot move it mid-gesture.
 */
function SpanColor({
  clip,
  range,
  color,
  disabled,
  commitText,
  onLeave,
}: {
  clip: ClipId;
  range: ByteRange | null;
  color: Rgba8;
  disabled: boolean;
  commitText: () => Promise<unknown>;
  onLeave: (event: FocusEvent<HTMLInputElement>) => void;
}) {
  const [gesture] = useState(createColorGesture<Rgba8>);
  useEffect(() => () => gesture.cancel(), [gesture]);
  const target = useRef<{ range: ByteRange; ready: Promise<unknown> } | null>(null);
  const sender: GestureSender<Rgba8> = (value, phase) => {
    const at = target.current;
    if (!at) return Promise.resolve();
    return at.ready.then(() =>
      commands.setTextSpanStyle(clip, at.range.start, at.range.end, { key: "color", value }, phase),
    );
  };
  const arm = () => {
    if (range) target.current = { range, ready: commitText() };
  };
  const input = useRef<HTMLInputElement>(null);
  // The native `change` event (the picker closed on a new colour); React's onChange is `input`.
  // A value set without a press or focus (keyboard, automation) arms itself on its first event.
  const ensureArmed = () => {
    if (!target.current) arm();
  };
  // The last picked value: React puts the controlled value back after each `input`, so a
  // `change` that follows in the same task reads the old (model) colour from the element.
  const picked = useRef<Rgba8 | null>(null);
  const onPicked = useEffectEvent((value: string) => {
    ensureArmed();
    const fromElement = colorFromInput(value, color);
    gesture.change(fromElement === color ? (picked.current ?? fromElement) : fromElement, sender);
    picked.current = null;
  });
  useEffect(() => {
    const element = input.current;
    if (!element) return;
    const onChange = () => onPicked(element.value);
    element.addEventListener("change", onChange);
    return () => element.removeEventListener("change", onChange);
  }, []);

  return (
    <label
      className={cn(
        "relative flex size-6 items-center justify-center rounded-md hover:bg-accent",
        disabled ? "opacity-50" : "cursor-pointer",
      )}
      title={t.text.format.color}
    >
      <Baseline className="size-3" aria-hidden />
      <span
        className="absolute inset-x-1 bottom-0.5 h-0.5 rounded-full"
        style={{ background: colorToInput(color) }}
      />
      <input
        ref={input}
        type="color"
        aria-label={t.text.format.color}
        data-testid="text-format-color"
        value={colorToInput(color)}
        disabled={disabled}
        className="absolute inset-0 cursor-pointer opacity-0 disabled:cursor-default"
        onPointerDown={arm}
        onFocus={arm}
        onChange={(event) => {
          ensureArmed();
          picked.current = colorFromInput(event.target.value, color);
          gesture.input(picked.current, sender);
        }}
        onBlur={(event) => {
          gesture.blur();
          onLeave(event);
        }}
      />
    </label>
  );
}
