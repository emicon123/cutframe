/**
 * Filler words in the transcript (F3.11; design `speech-tools.md` §2, §4.4): what Rust found, in
 * two groups with checkboxes, each match in its context. Hesitation sounds start checked, phrases
 * do not. The checked ones are shaded on the timeline and cut in one undo step.
 */
import { ArrowLeft, Scissors } from "lucide-react";
import { useId, useMemo, useState } from "react";

import { commands, type FillerMatch, type FillerTier, type TimeRange, type TrackId } from "@/bindings";
import { Button } from "@/components/ui/button";
import { NativeSelect } from "@/components/ui/native-select";
import { CheckField } from "@/features/inspector/fields";
import { t } from "@/i18n";
import { useProjectQuery } from "@/ipc/projectQuery";
import { FLICKS_PER_SECOND, formatTenths } from "@/lib/time";
import { useCutPreview } from "@/stores/cutPreviewStore";
import { seekTo } from "@/stores/playheadStore";

import { cutWords } from "./captionActions";
import { setFillerLanguage, useCaptionStore } from "./captionStore";
import type { SpeechScope } from "./speechScope";
import { matchContext, matchFits, type Transcript } from "./transcript";

const tf = t.captions.fillers;
const TIERS: readonly FillerTier[] = ["sound", "phrase"];
const LANGUAGES = ["pl", "en"] as const;
const NO_RANGES: readonly TimeRange[] = [];

/** Names a match across answers, as long as its words keep their places. */
const keyOf = (match: FillerMatch): string =>
  `${match.words.map(({ clip, index }) => `${clip}:${index}`).join()} ${match.text}`;

/** Whether `match` is cut: sounds unless switched off, phrases only when switched on. */
const isChecked = (match: FillerMatch, switched: ReadonlySet<string>): boolean =>
  (match.tier === "sound") !== switched.has(keyOf(match));

export function FillerList({
  track,
  locked,
  transcript,
  scope,
  onClose,
}: {
  track: TrackId;
  locked: boolean;
  transcript: Transcript;
  scope: SpeechScope | null;
  onClose: () => void;
}) {
  const id = useId();
  const language = useCaptionStore((s) => s.fillerLanguage);
  const found = useProjectQuery(`${track} ${language}`, () => commands.findFillerWords(track, language));
  const matches = useMemo(
    () => found && found.filter((match) => matchFits(transcript, match)),
    [found, transcript],
  );
  const [removing, setRemoving] = useState(false);
  /** Matches whose box differs from its group's default. */
  const [switched, setSwitched] = useState<ReadonlySet<string>>(new Set());
  const checked = useMemo(
    () => (matches ?? []).filter((match) => isChecked(match, switched)),
    [matches, switched],
  );
  useCutPreview(checked.length > 0 ? checked : NO_RANGES);

  const check = (group: readonly FillerMatch[], on: boolean) => {
    const next = new Set(switched);
    for (const match of group) {
      if ((match.tier === "sound") === on) next.delete(keyOf(match));
      else next.add(keyOf(match));
    }
    setSwitched(next);
  };

  const remove = async () => {
    if (!scope) return;
    const words = checked.flatMap((match) => match.words);
    // The words left get new places, so the old switches would name other matches.
    setRemoving(true);
    if (await cutWords(words, scope, true)) setSwitched(new Set());
    setRemoving(false);
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col" data-testid="fillers">
      <div className="flex shrink-0 flex-col gap-2 border-b p-3">
        <div className="flex items-center gap-1">
          <Button
            size="icon-xs"
            variant="ghost"
            aria-label={tf.back}
            title={tf.back}
            data-testid="fillers-back"
            onClick={onClose}
          >
            <ArrowLeft aria-hidden />
          </Button>
          <h3 className="text-xs font-semibold">{tf.title}</h3>
        </div>
        <div className="flex items-center gap-2 text-xs">
          <label htmlFor={id} className="shrink-0 text-muted-foreground">
            {tf.language}
          </label>
          <NativeSelect
            id={id}
            className="h-7 min-w-0 px-2 text-xs"
            value={language}
            data-testid="fillers-language"
            onChange={(event) => {
              const picked = LANGUAGES.find((each) => each === event.target.value);
              if (picked) setFillerLanguage(picked);
            }}
          >
            {LANGUAGES.map((each) => (
              <option key={each} value={each}>
                {tf.languages[each]}
              </option>
            ))}
          </NativeSelect>
        </div>
        <Button
          size="xs"
          disabled={checked.length === 0 || !scope || locked || removing}
          data-testid="fillers-remove"
          onClick={() => void remove()}
        >
          <Scissors aria-hidden />
          {checked.length === 0 ? tf.removeNone : tf.remove(checked.length)}
        </Button>
        <p className="text-xs text-muted-foreground">{locked ? t.captions.locked : tf.limit}</p>
      </div>
      {matches?.length === 0 ? (
        <div className="flex flex-col gap-1 p-3 text-xs text-muted-foreground" data-testid="fillers-none">
          <p className="text-foreground">{tf.nothing}</p>
          <p>{tf.nothingHint}</p>
        </div>
      ) : (
        <div className="min-h-32 flex-1 overflow-y-auto" role="group" aria-label={tf.list}>
          {TIERS.map((tier) => {
            const group = (matches ?? []).filter((match) => match.tier === tier);
            if (group.length === 0) return null;
            const on = group.filter((match) => isChecked(match, switched)).length;
            return (
              <section key={tier} aria-label={tf.tiers[tier]}>
                <header className="sticky top-0 z-10 flex flex-col border-b bg-panel-solid px-3 py-1.5 text-xs font-medium">
                  <CheckField
                    label={`${tf.tiers[tier]} (${group.length})`}
                    checked={on > 0}
                    mixed={on > 0 && on < group.length}
                    testId={`fillers-all-${tier}`}
                    onChange={() => check(group, on < group.length)}
                  />
                  {tier === "phrase" && (
                    <span className="pl-5.5 font-normal text-muted-foreground">{tf.phraseHint}</span>
                  )}
                </header>
                <ul>
                  {group.map((match) => (
                    <FillerRow
                      key={keyOf(match)}
                      match={match}
                      transcript={transcript}
                      checked={isChecked(match, switched)}
                      onCheck={(next) => check([match], next)}
                    />
                  ))}
                </ul>
              </section>
            );
          })}
        </div>
      )}
    </div>
  );
}

function FillerRow({
  match,
  transcript,
  checked,
  onCheck,
}: {
  match: FillerMatch;
  transcript: Transcript;
  checked: boolean;
  onCheck: (checked: boolean) => void;
}) {
  const time = formatTenths(match.start);
  const { before, after } = useMemo(() => matchContext(transcript, match), [transcript, match]);
  return (
    <li
      className="flex items-start gap-2 px-3 py-1 text-xs [contain-intrinsic-size:auto_1.75rem] [content-visibility:auto] hover:bg-accent/60"
      data-testid="fillers-row"
      data-tier={match.tier}
      data-checked={checked}
    >
      <input
        type="checkbox"
        aria-label={tf.cut(match.text, time)}
        className="mt-0.5 size-3.5 shrink-0 accent-primary focus-visible:outline-2 focus-visible:outline-ring"
        checked={checked}
        onChange={(event) => onCheck(event.target.checked)}
      />
      <button
        type="button"
        title={tf.play}
        className="flex min-w-0 flex-1 items-start gap-2 text-left focus-visible:outline-2 focus-visible:outline-ring"
        onClick={() => seekTo(Math.max(0, match.start - FLICKS_PER_SECOND), "exact")}
      >
        <span className="shrink-0 text-muted-foreground tabular-nums">{time}</span>
        <span className="min-w-0 break-words text-muted-foreground">
          {before} <strong className="font-semibold text-foreground">{match.text}</strong> {after}
        </span>
      </button>
    </li>
  );
}
