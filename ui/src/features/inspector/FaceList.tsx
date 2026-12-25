/**
 * The faces found in a clip, to choose which ones to blur (F3.39, task 0775; design
 * `region-tracking.md` §14): each with its picture, the number its box has on the paused preview
 * and a tick. A click on a box ticks the face too.
 */
import { Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { useShallow } from "zustand/react/shallow";

import type { MediaView_Serialize, TrackedRegionView } from "@/bindings";
import { Button } from "@/components/ui/button";
import {
  blurChosen,
  chooseFaces,
  facesOf,
  isBlurred,
  listFaces,
  MAX_BLURRED_REGIONS,
  setFaceBoxes,
  toggleFace,
  useFaceChoiceStore,
} from "@/features/tracking/faceChoice";
import { regionLabel } from "@/features/tracking/regionName";
import { removeTrackedObject } from "@/features/tracking/trackingActions";
import { t } from "@/i18n";
import { faceUrl, retryDelay } from "@/ipc/media";
import { cn } from "@/lib/utils";

import { RegionName } from "./RegionName";
import type { InspectorItem } from "./sections";

const tf = t.inspector.faceBlur;
const tt = t.inspector.tracking;

export function FaceList({
  item,
  regions,
  defaultStrength,
}: {
  item: InspectorItem;
  regions: readonly TrackedRegionView[];
  defaultStrength: number;
}) {
  const { boxes, chosen } = useFaceChoiceStore(useShallow((s) => ({ boxes: s.boxes, chosen: s.chosen })));
  const { clip, media } = item;
  const faces = facesOf(clip, regions);
  const some = faces.length > 0;
  // The boxes show on the preview while the list does.
  useEffect(() => (some ? listFaces(clip.id) : undefined), [clip.id, some]);
  if (!some || !media) return null;
  const ids = faces.map((face) => face.id);
  const ticked = ids.filter((id) => chosen.has(id));
  const tooMany = ticked.length > MAX_BLURRED_REGIONS;
  const locked = item.track.locked;
  return (
    <div className="flex flex-col gap-1.5 border-t pt-2" data-testid="face-list">
      <div className="flex items-center gap-2 text-xs">
        <span className="flex-1 text-muted-foreground">{tf.choose}</span>
        <Button
          size="xs"
          variant="ghost"
          data-testid="face-list-all"
          onClick={() => chooseFaces(ids, ticked.length < ids.length)}
        >
          {ticked.length < ids.length ? tf.chooseAll : tf.chooseNone}
        </Button>
      </div>
      <ul className="flex flex-col gap-1" aria-label={tf.list}>
        {faces.map((face) => (
          <FaceRow
            key={face.id}
            face={face}
            media={media}
            chosen={chosen.has(face.id)}
            blurred={isBlurred(clip, face.id)}
          />
        ))}
      </ul>
      <label className="flex items-center gap-2 text-xs text-muted-foreground">
        <input
          type="checkbox"
          checked={boxes}
          data-testid="face-list-boxes"
          onChange={(event) => setFaceBoxes(event.target.checked)}
        />
        {tf.boxes}
      </label>
      <Button
        size="xs"
        disabled={locked || ticked.length === 0 || tooMany}
        data-testid="face-list-blur"
        onClick={() => void blurChosen(clip.id, ticked, defaultStrength)}
      >
        {tf.blurChosen(ticked.length)}
      </Button>
      <p className={cn("text-2xs", tooMany ? "text-destructive" : "text-muted-foreground")}>
        {tooMany ? tf.tooMany(MAX_BLURRED_REGIONS) : tf.returning}
      </p>
    </div>
  );
}

function FaceRow({
  face,
  media,
  chosen,
  blurred,
}: {
  face: TrackedRegionView;
  media: MediaView_Serialize;
  chosen: boolean;
  blurred: boolean;
}) {
  const label = regionLabel(face);
  const toggle = () => toggleFace(face.id);
  return (
    <li
      className={cn("flex items-center gap-2 rounded-sm px-1 py-0.5", chosen && "bg-accent")}
      data-testid={`face-row-${face.id}`}
      data-chosen={chosen}
    >
      <input
        type="checkbox"
        aria-label={tf.chooseFace(label)}
        checked={chosen}
        data-testid="face-row-choose"
        onChange={toggle}
      />
      <FacePicture key={faceUrl(media, face.id)} url={faceUrl(media, face.id)} number={face.number} />
      <RegionName region={face} pressed={chosen} onClick={toggle} />
      {blurred && (
        <span className="text-2xs text-muted-foreground" data-testid="face-row-blurred">
          {tf.isBlurred}
        </span>
      )}
      <Button
        size="icon-xs"
        variant="ghost"
        aria-label={tt.removeLabel(label)}
        title={tt.removeLabel(label)}
        data-testid="face-row-delete"
        onClick={() => removeTrackedObject(face.id)}
      >
        <Trash2 aria-hidden />
      </Button>
    </li>
  );
}

/** The face's picture with its number; the number alone while it loads or when it cannot. */
function FacePicture({ url, number }: { url: string; number: number }) {
  const [state, setState] = useState({ attempt: 0, ready: false, waiting: false });
  const { attempt, ready, waiting } = state;
  useEffect(() => {
    const delay = waiting ? retryDelay(attempt) : null;
    if (delay === null) return;
    const timer = setTimeout(() => setState({ attempt: attempt + 1, ready: false, waiting: false }), delay);
    return () => clearTimeout(timer);
  }, [attempt, waiting]);
  return (
    <span className="relative size-9 shrink-0 overflow-hidden rounded-sm bg-muted">
      {!waiting && (
        <img
          src={attempt === 0 ? url : `${url}&retry=${attempt}`}
          alt=""
          draggable={false}
          className={cn("size-full object-cover", !ready && "invisible")}
          onLoad={() => setState((s) => ({ ...s, ready: true }))}
          onError={() => setState((s) => ({ ...s, ready: false, waiting: true }))}
        />
      )}
      <span className="absolute top-0 left-0 rounded-br-sm bg-black/75 px-1 text-2xs text-white tabular-nums">
        {number}
      </span>
    </span>
  );
}
