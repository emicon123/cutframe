/**
 * Inspector → Canvas (F1.76), shown with the project when no clip is selected: what fills the
 * canvas behind the main track. A colour (native picker: a gesture while it is open, plus a hex
 * field), the main-track clip blurred (amount slider, a gesture) or an image from the project's
 * media. Each pick or typed value is one `setCanvasBackground` commit.
 */
import { useEffect, useState } from "react";

import {
  type CanvasBackground,
  commands,
  type EditPhase,
  type MediaView_Serialize,
  type ProjectView_Serialize,
  type Rgba8,
} from "@/bindings";
import { Button } from "@/components/ui/button";
import { Thumbnail } from "@/features/media-bin/Thumbnail";
import { t } from "@/i18n";
import { beginGesture, type GestureSender } from "@/ipc/gesture";
import { cn } from "@/lib/utils";

import { createColorGesture } from "./colorGesture";
import { SliderField, ValueField } from "./fields";
import {
  blurFromPercent,
  colorFromInput,
  colorToInput,
  DEFAULT_BACKGROUND_COLOR,
  DEFAULT_BLUR,
  formatBlur,
  formatColor,
  num,
  parseBlur,
  parseColor,
} from "./transformValues";

const KINDS = ["color", "blur", "image"] as const satisfies readonly CanvasBackground["kind"][];

const sendBackground = (background: CanvasBackground, phase: EditPhase) =>
  commands.setCanvasBackground(background, phase);

const commitBackground = (background: CanvasBackground) =>
  void beginGesture(sendBackground).commit(background);

export function CanvasSection({ project }: { project: ProjectView_Serialize }) {
  const { background } = project;
  const images = project.media.filter((item) => item.kind === "image");
  const [firstImage] = images;

  const switchTo = (kind: CanvasBackground["kind"]) => {
    if (kind === background.kind) return;
    if (kind === "color") commitBackground({ kind, color: DEFAULT_BACKGROUND_COLOR });
    if (kind === "blur") commitBackground({ kind, amount: DEFAULT_BLUR });
    if (kind === "image" && firstImage) commitBackground({ kind, media: firstImage.id });
  };

  return (
    <section aria-label={t.inspector.canvas.title} className="flex flex-col gap-3">
      <h3 className="text-xs font-semibold tracking-wide text-muted-foreground uppercase">
        {t.inspector.canvas.title}
      </h3>
      <div role="group" aria-label={t.inspector.canvas.background} className="flex gap-1">
        {KINDS.map((kind) => {
          const on = background.kind === kind;
          return (
            <Button
              key={kind}
              size="xs"
              variant={on ? "secondary" : "outline"}
              className="flex-1"
              aria-pressed={on}
              disabled={kind === "image" && !firstImage}
              onClick={() => switchTo(kind)}
            >
              {t.inspector.canvas.kinds[kind]}
            </Button>
          );
        })}
      </div>
      {background.kind === "color" && <ColorField color={background.color} />}
      {background.kind === "blur" && (
        <>
          <SliderField
            label={t.inspector.canvas.blur}
            value={num(background.amount, DEFAULT_BLUR)}
            min={0}
            max={100}
            toSlider={(amount) => amount * 100}
            fromSlider={blurFromPercent}
            format={formatBlur}
            parse={parseBlur}
            unit={t.inspector.units.percent}
            send={(amount, phase) => sendBackground({ kind: "blur", amount }, phase)}
          />
          <p className="text-xs text-muted-foreground">{t.inspector.canvas.blurHint}</p>
        </>
      )}
      {images.length === 0 && <p className="text-xs text-muted-foreground">{t.inspector.canvas.noImages}</p>}
      {background.kind === "image" && <ImagePicker images={images} selected={background.media} />}
    </section>
  );
}

function ColorField({ color }: { color: Rgba8 }) {
  const [gesture] = useState(createColorGesture<Rgba8>);
  // A pick still open when the panel goes away (a clip got selected) is cancelled.
  useEffect(() => () => gesture.cancel(), [gesture]);
  const send: GestureSender<Rgba8> = (value, phase) => sendBackground({ kind: "color", color: value }, phase);

  return (
    <div className="flex items-center gap-2">
      <input
        type="color"
        aria-label={t.inspector.canvas.color}
        value={colorToInput(color)}
        className="h-7 w-10 shrink-0 cursor-pointer rounded-md border border-input bg-transparent focus-visible:outline-2 focus-visible:outline-ring"
        // React's onChange is the `input` event: the picker is being dragged.
        onChange={(event) => gesture.input(colorFromInput(event.target.value, color), send)}
        onBlur={gesture.blur}
        // The native `change` event: the picker closed on a new colour.
        ref={(element) => {
          if (!element) return;
          const onChange = () => gesture.change(colorFromInput(element.value, color), send);
          element.addEventListener("change", onChange);
          return () => element.removeEventListener("change", onChange);
        }}
      />
      <ValueField
        aria-label={t.inspector.canvas.colorHex}
        className="w-auto flex-1"
        inputMode="text"
        value={color}
        format={formatColor}
        parse={parseColor}
        onCommit={(value) => commitBackground({ kind: "color", color: value })}
      />
    </div>
  );
}

function ImagePicker({ images, selected }: { images: MediaView_Serialize[]; selected: string }) {
  return (
    <div role="group" aria-label={t.inspector.canvas.image} className="grid grid-cols-3 gap-2">
      {images.map((item) => {
        const on = item.id === selected;
        return (
          <button
            key={item.id}
            type="button"
            aria-pressed={on}
            title={item.fileName}
            className={cn(
              "flex min-w-0 flex-col gap-1 rounded-md border p-1 text-left text-xs outline-none focus-visible:ring-[3px] focus-visible:ring-ring/50",
              on ? "border-primary bg-secondary" : "border-transparent hover:bg-accent",
            )}
            onClick={() => {
              if (!on) commitBackground({ kind: "image", media: item.id });
            }}
          >
            <Thumbnail item={item} className="aspect-video w-full" />
            <span className="truncate">{item.fileName}</span>
          </button>
        );
      })}
    </div>
  );
}
