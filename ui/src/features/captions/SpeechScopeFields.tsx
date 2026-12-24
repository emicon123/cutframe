import { useId } from "react";

import { NativeSelect } from "@/components/ui/native-select";
import { CheckField } from "@/features/inspector/fields";
import { t } from "@/i18n";
import { displayTrackName } from "@/lib/defaultNames";
import { useProjectStore } from "@/stores/projectStore";

import { setCutMain, setSpeechTrack } from "./captionStore";
import type { SpeechScopeState } from "./speechScope";

/** *Speech track* and *Also cut the picture*, shared by the speech tools (design §2). */
export function SpeechScopeFields({ tracks, scope }: SpeechScopeState) {
  const id = useId();
  const project = useProjectStore((s) => s.state?.project);
  const ts = t.captions.scope;
  if (tracks === null) return null;
  if (!scope) {
    return (
      <p className="text-xs text-muted-foreground" data-testid="speech-scope-none">
        {ts.none}
      </p>
    );
  }
  const nameOf = (track: string) =>
    displayTrackName(project?.tracks.find((each) => each.id === track)?.name ?? "");
  return (
    <div className="flex flex-col gap-1.5 text-xs">
      <div className="flex items-center gap-2">
        <label htmlFor={id} className="shrink-0 text-muted-foreground">
          {ts.track}
        </label>
        <NativeSelect
          id={id}
          className="h-7 min-w-0 px-2 text-xs"
          value={scope.track}
          data-testid="speech-track"
          onChange={(event) => setSpeechTrack(event.target.value)}
        >
          {tracks.map((each) => (
            <option key={each.track} value={each.track}>
              {nameOf(each.track)}
            </option>
          ))}
        </NativeSelect>
      </div>
      <span title={scope.forced ? ts.forcedHint : ts.cutPictureHint}>
        <CheckField
          label={ts.cutPicture}
          checked={scope.cutMain}
          disabled={scope.forced}
          testId="speech-cut-picture"
          onChange={setCutMain}
        />
      </span>
    </div>
  );
}
