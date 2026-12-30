import { FILMSTRIP_FRAME_HEIGHT, type MediaView_Serialize, type Time } from "@/bindings";
import { filmstripTileUrl } from "@/ipc/media";
import { cn } from "@/lib/utils";

import { skimFrame, tileBackground } from "./skim";
import { Thumbnail } from "./Thumbnail";

/** The filmstrip frame nearest to `time`, or the poster where there is no filmstrip. */
export function MomentPicture({
  item,
  time,
  className = "w-20",
}: {
  item: MediaView_Serialize;
  time: Time;
  className?: string;
}) {
  const layout = item.filmstrip;
  const frame = layout && item.duration ? skimFrame(layout, time / item.duration) : null;
  if (!layout || !frame) return <Thumbnail item={item} className={cn("aspect-video shrink-0", className)} />;
  return (
    <span
      className={cn(
        "flex aspect-video shrink-0 justify-center overflow-hidden rounded-sm bg-muted",
        className,
      )}
    >
      <span
        className="h-full max-w-full bg-no-repeat"
        data-testid="content-frame"
        style={{
          aspectRatio: `${layout.frameWidth} / ${FILMSTRIP_FRAME_HEIGHT}`,
          backgroundImage: `url("${filmstripTileUrl(item, frame.tile)}")`,
          ...tileBackground(frame),
        }}
      />
    </span>
  );
}
