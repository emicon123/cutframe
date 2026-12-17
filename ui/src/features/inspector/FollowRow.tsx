/**
 * Transform → Follow (F3.38, task 0766; design `region-tracking.md` §2.2): makes the selected
 * clip (title, sticker, shape, picture-in-picture) move with an object tracked in a video clip
 * under it in time. Its position is keyed so it keeps the offset it has from the object at the
 * playhead; following again replaces those keys.
 */
import { useState } from "react";

import type { ProjectView_Serialize } from "@/bindings";
import { Button } from "@/components/ui/button";
import { NativeSelect } from "@/components/ui/native-select";
import { candidateKey, followCandidates } from "@/features/tracking/followCandidates";
import { followTrackedObject } from "@/features/tracking/trackingActions";
import { t } from "@/i18n";

import { FieldGroup } from "./fields";
import type { InspectorItem } from "./sections";

const tt = t.inspector.tracking;

export function FollowRow({ item, project }: { item: InspectorItem; project: ProjectView_Serialize }) {
  const [chosen, setChosen] = useState("");
  const candidates = followCandidates(project.tracks, project.trackedRegions, item.clip.id, tt.candidate);
  if (candidates.length === 0) return null;
  // The first candidate until the user picks one (or after the picked one went away).
  const current = candidates.find((c) => candidateKey(c) === chosen) ?? candidates[0];
  if (!current) return null;
  const disabled = item.track.locked;
  return (
    <FieldGroup label={tt.follow}>
      <div className="flex gap-1">
        <NativeSelect
          aria-label={tt.followSelect}
          className="h-7 min-w-0 flex-1 px-2 text-xs"
          value={candidateKey(current)}
          disabled={disabled}
          data-testid="follow-object-select"
          onChange={(event) => setChosen(event.target.value)}
        >
          {candidates.map((c) => (
            <option key={candidateKey(c)} value={candidateKey(c)}>
              {c.label}
            </option>
          ))}
        </NativeSelect>
        <Button
          size="xs"
          variant="outline"
          title={tt.followHint}
          disabled={disabled}
          data-testid="follow-object-apply"
          onClick={() => followTrackedObject(item.clip.id, current.source, current.region)}
        >
          {tt.followButton}
        </Button>
      </div>
      <p className="text-2xs text-muted-foreground">{tt.followHint}</p>
    </FieldGroup>
  );
}
