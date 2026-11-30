/**
 * Inspector → Canvas (F1.76), shown with the project when no clip is selected: what fills the
 * canvas behind the main track. A colour (native picker: a gesture while it is open, plus a hex
 * field), the main-track clip blurred (amount slider, a gesture) or an image from the project's
 * media. Each pick or typed value is one `setCanvasBackground` commit.
 */
import {
  type CanvasBackground,
  commands,
  type EditPhase,
  type MediaView_Serialize,
  type ProjectView_Serialize,
} from "@/bindings";
import { Button } from "@/components/ui/button";
import { Thumbnail } from "@/features/media-bin/Thumbnail";
import { t } from "@/i18n";
import { beginGesture } from "@/ipc/gesture";
import { cn } from "@/lib/utils";

import { ColorField, SliderField } from "./fields";
import {
  blurFromPercent,
  DEFAULT_BACKGROUND_COLOR,
  DEFAULT_BLUR,
  formatBlur,
  num,
  parseBlur,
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
      {background.kind === "color" && (
        <ColorField
          label={t.inspector.canvas.color}
          hexLabel={t.inspector.canvas.colorHex}
          color={background.color}
          send={(color, phase) => sendBackground({ kind: "color", color }, phase)}
        />
      )}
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
