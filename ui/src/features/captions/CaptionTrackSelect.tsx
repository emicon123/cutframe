import type { TrackId } from "@/bindings";
import { NativeSelect } from "@/components/ui/native-select";
import { t } from "@/i18n";
import { displayTrackName } from "@/lib/defaultNames";

import { setCaptionTrack } from "./captionStore";

/** Picks the caption track the panel shows; nothing while there is only one. */
export function CaptionTrackSelect({
  track,
  tracks,
}: {
  track: TrackId;
  tracks: readonly { id: TrackId; name: string }[];
}) {
  if (tracks.length < 2) return null;
  return (
    <NativeSelect
      aria-label={t.captions.track}
      className="h-7 text-xs"
      value={track}
      onChange={(event) => setCaptionTrack(event.target.value)}
    >
      {tracks.map((each) => (
        <option key={each.id} value={each.id}>
          {displayTrackName(each.name)}
        </option>
      ))}
    </NativeSelect>
  );
}
