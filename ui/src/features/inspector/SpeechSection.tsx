/**
 * Inspector → Read aloud (F3.09; design `speech-tools.md` §2): speech for the selected titles and
 * captions with a voice installed in the operating system.
 */
import { useEffect, useId, useRef } from "react";

import { Button } from "@/components/ui/button";
import { NativeSelect } from "@/components/ui/native-select";
import { Slider } from "@/components/ui/slider";
import { languageName } from "@/features/captions/languages";
import {
  cancelReadAloud,
  chosenVoice,
  loadVoices,
  RATE_RANGE,
  setRate,
  setVoice,
  startReadAloud,
  useReadAloudStore,
} from "@/features/captions/readAloud";
import { InlineJobProgress } from "@/features/jobs/InlineJobProgress";
import { locale, t } from "@/i18n";
import { isMac } from "@/lib/platform";
import { useUiStore } from "@/stores/uiStore";

import { NumberField } from "./fields";
import type { SectionProps } from "./sections";
import { formatDecimal } from "./transformValues";
import { clamp, parseNumber } from "./values";

const tr = t.inspector.readAloud;
const formatRate = (rate: number) => formatDecimal(rate, 2);

export function SpeechSection({ targets }: SectionProps) {
  const ids = { voice: useId(), rate: useId() };
  const { job, voices, rate } = useReadAloudStore();
  const voice = useReadAloudStore(chosenVoice);
  const requested = useUiStore((s) => s.readAloudRequested);
  const root = useRef<HTMLDivElement>(null);

  useEffect(() => void loadVoices(), []);

  // "Read aloud…" in the clip menu brings the section into view.
  useEffect(() => {
    if (!requested) return;
    root.current?.scrollIntoView({ block: "center" });
    useUiStore.getState().setReadAloudRequested(false);
  }, [requested]);

  return (
    <div ref={root} className="flex flex-col gap-2" data-testid="read-aloud">
      {job ? (
        <InlineJobProgress
          label={tr.creating}
          progress={job.progress}
          cancelling={job.cancelling}
          onCancel={cancelReadAloud}
          testId="read-aloud-progress"
        />
      ) : voices === null ? null : voice === null ? (
        <div className="flex flex-col items-start gap-2 text-xs" data-testid="read-aloud-no-voices">
          <p className="font-medium">{tr.noVoices}</p>
          <p className="text-muted-foreground">{isMac() ? tr.addVoiceMac : tr.addVoiceWindows}</p>
          <Button
            size="xs"
            variant="outline"
            data-testid="read-aloud-check-again"
            onClick={() => void loadVoices()}
          >
            {tr.checkAgain}
          </Button>
        </div>
      ) : (
        <>
          <div className="flex items-center gap-2">
            <label htmlFor={ids.voice} className="w-16 shrink-0 text-xs text-muted-foreground">
              {tr.voice}
            </label>
            <NativeSelect
              id={ids.voice}
              className="h-7 min-w-0 flex-1 px-2 text-xs"
              value={voice.id}
              data-testid="read-aloud-voice"
              onChange={(event) => setVoice(event.target.value)}
            >
              {voices.map((each) => (
                <option key={each.id} value={each.id}>
                  {tr.voiceName(each.name, languageName(each.language.split("-")[0] ?? "", locale))}
                </option>
              ))}
            </NativeSelect>
          </div>
          <div className="flex items-center gap-2">
            <label htmlFor={ids.rate} className="w-16 shrink-0 text-xs text-muted-foreground">
              {tr.rate}
            </label>
            <Slider
              aria-label={tr.rate}
              className="min-w-0 flex-1"
              min={RATE_RANGE.min}
              max={RATE_RANGE.max}
              step={0.05}
              value={[rate]}
              onValueChange={([next]) => {
                if (next !== undefined) setRate(next);
              }}
            />
            <NumberField
              id={ids.rate}
              className="w-20"
              value={rate}
              format={formatRate}
              parse={(text) => {
                const typed = parseNumber(text);
                return typed === null ? null : clamp(typed, RATE_RANGE.min, RATE_RANGE.max);
              }}
              unit="×"
              testId="read-aloud-rate"
              onCommit={setRate}
            />
          </div>
          <Button
            size="xs"
            data-testid="read-aloud-create"
            onClick={() => void startReadAloud(targets.map((item) => item.clip.id))}
          >
            {tr.create(targets.length)}
          </Button>
          <p className="text-xs text-muted-foreground">{tr.hint}</p>
        </>
      )}
    </div>
  );
}
