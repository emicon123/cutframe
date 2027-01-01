/**
 * Edit → Auto captions… (F3.01; design `captions.md` §2): language, model, style, line length and
 * position, a consent step before the first model download, then the job's progress with Cancel.
 * Closing the dialog keeps the job running (the status bar shows it); the result is a toast and
 * the captions panel opens on the new track. Hides the native preview while open (ADR-0005 §4).
 */
import { Trash2 } from "lucide-react";
import { useEffect, useId, useState } from "react";

import { commands, type ProjectSettings, type SpeechModel, type SpeechModelInfo } from "@/bindings";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { NativeSelect } from "@/components/ui/native-select";
import { Field } from "@/features/export/Field";
import { formatBytes } from "@/features/preferences/preferences";
import { CheckField } from "@/features/inspector/fields";
import { localized } from "@/features/library/effects";
import { usePreviewOccluder } from "@/features/preview/occlusion";
import { locale, t } from "@/i18n";
import { logError } from "@/ipc/errors";
import { cn } from "@/lib/utils";
import { run } from "@/stores/appStore";
import { useProjectStore } from "@/stores/projectStore";
import { showToast } from "@/stores/toastStore";

import { cancelTranscription, startErrorText, startTranscription } from "./captionActions";
import { CAPTION_POSITIONS, type CaptionPosition, defaultMaxChars, positionY } from "./captions";
import { closeTranscriptionDialog, type TranscriptionJob, useCaptionStore } from "./captionStore";
import {
  AUTO_LANGUAGE,
  canKeepFillers,
  initialLanguage,
  languageOptions,
  languageSetting,
  rememberLanguage,
} from "./languages";
import { CAPTION_PRESETS, type CaptionPresetId, DEFAULT_PRESET, presetStyle } from "./presets";
import { jobView, modelOptionText } from "./progress";

const MODELS: readonly SpeechModel[] = ["accurate", "fast"];
/** `TranscriptionSettings.maxChars` bounds. */
export const MAX_CHARS_RANGE = [10, 80] as const;

export function TranscriptionDialog() {
  const open = useCaptionStore((s) => s.dialogOpen);
  const settings = useProjectStore((s) => (open ? (s.state?.project.settings ?? null) : null));
  usePreviewOccluder(open);
  const tt = t.captions.transcription;

  return (
    <Dialog open={open && settings !== null} onOpenChange={(next) => !next && closeTranscriptionDialog()}>
      <DialogContent className="sm:max-w-lg" closeLabel={tt.close}>
        <DialogHeader>
          <DialogTitle>{tt.title}</DialogTitle>
          <DialogDescription>{tt.description}</DialogDescription>
        </DialogHeader>
        {settings && <TranscriptionBody settings={settings} />}
      </DialogContent>
    </Dialog>
  );
}

/** The models from `listSpeechModels`: `null` while loading, `"failed"` when the call failed. */
type Models = SpeechModelInfo[] | null | "failed";

function useSpeechModels(): [Models, () => void] {
  const [models, setModels] = useState<Models>(null);
  const [version, setVersion] = useState(0);
  useEffect(() => {
    let live = true;
    commands.listSpeechModels().then(
      (list) => live && setModels(list),
      (error: unknown) => {
        logError(error);
        if (live) setModels("failed");
      },
    );
    return () => {
      live = false;
    };
  }, [version]);
  return [models, () => setVersion((v) => v + 1)];
}

function TranscriptionBody({ settings }: { settings: ProjectSettings }) {
  const job = useCaptionStore((s) => s.job);
  const [models, refreshModels] = useSpeechModels();
  const [model, setModel] = useState<SpeechModel>("accurate");
  const [language, setLanguage] = useState(() => initialLanguage(locale));
  const [preset, setPreset] = useState<CaptionPresetId>(DEFAULT_PRESET);
  const [maxChars, setMaxChars] = useState(() => defaultMaxChars(settings));
  const [position, setPosition] = useState<CaptionPosition>("bottom");
  const [keepFillers, setKeepFillers] = useState(() => useCaptionStore.getState().keepFillers);
  const [consent, setConsent] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [starting, setStarting] = useState(false);
  const ids = { language: useId(), model: useId(), style: useId(), maxChars: useId(), position: useId() };
  const tt = t.captions.transcription;

  const info = Array.isArray(models) ? (models.find((m) => m.model === model) ?? null) : null;

  if (job) return <JobProgress job={job} model={info} />;

  const start = async (allowDownload: boolean) => {
    setStarting(true);
    setError(null);
    rememberLanguage(language);
    const failure = await startTranscription({
      model,
      language: languageSetting(language),
      style: presetStyle(preset),
      positionY: positionY(position, settings),
      maxChars: Math.min(MAX_CHARS_RANGE[1], Math.max(MAX_CHARS_RANGE[0], Math.round(maxChars))),
      allowDownload,
      keepFillers: keepFillers && canKeepFillers(language),
    });
    setStarting(false);
    setConsent(false);
    if (failure) setError(startErrorText(failure));
  };

  const deleteModel = async () => {
    const done = await run(commands.deleteSpeechModel(model));
    if (done !== undefined) showToast({ tone: "info", text: tt.modelDeleted(tt.models[model]) });
    refreshModels();
  };

  if (consent && info) {
    return (
      <div className="grid gap-4">
        <h3 className="font-semibold">{tt.consentTitle}</h3>
        <p className="text-sm">{tt.consent(formatBytes(info.bytes))}</p>
        {error && (
          <p role="alert" className="text-sm text-destructive">
            {error}
          </p>
        )}
        <DialogFooter>
          <Button type="button" variant="ghost" onClick={() => setConsent(false)}>
            {tt.back}
          </Button>
          <Button type="button" disabled={starting} onClick={() => void start(true)}>
            {tt.downloadAndStart}
          </Button>
        </DialogFooter>
      </div>
    );
  }

  return (
    <form
      className="grid gap-4"
      noValidate
      onSubmit={(event) => {
        event.preventDefault();
        if (!info) return;
        if (info.downloaded) void start(false);
        else setConsent(true);
      }}
    >
      <Field label={tt.language} htmlFor={ids.language}>
        <NativeSelect id={ids.language} value={language} onChange={(e) => setLanguage(e.target.value)}>
          <option value={AUTO_LANGUAGE}>{tt.autoDetect}</option>
          {languageOptions(locale).map((option) => (
            <option key={option.code} value={option.code}>
              {option.name}
            </option>
          ))}
        </NativeSelect>
      </Field>
      <div className="grid gap-1 text-sm">
        <CheckField
          label={tt.keepFillers}
          checked={keepFillers && canKeepFillers(language)}
          disabled={!canKeepFillers(language)}
          testId="transcription-keep-fillers"
          onChange={setKeepFillers}
        />
        <p className="text-xs text-muted-foreground">
          {canKeepFillers(language) ? tt.keepFillersHint : tt.keepFillersLanguages}
        </p>
      </div>
      <Field label={tt.model} htmlFor={ids.model}>
        <div className="flex gap-1.5">
          <NativeSelect
            id={ids.model}
            value={model}
            disabled={!Array.isArray(models)}
            onChange={(e) => {
              const picked = MODELS.find((m) => m === e.target.value);
              if (picked) setModel(picked);
            }}
          >
            {MODELS.map((m) => {
              const listed = Array.isArray(models) ? models.find((each) => each.model === m) : undefined;
              return (
                <option key={m} value={m}>
                  {listed ? modelOptionText(listed) : tt.models[m]}
                </option>
              );
            })}
          </NativeSelect>
          <Button
            type="button"
            variant="outline"
            size="icon"
            aria-label={tt.deleteModelLabel(tt.models[model])}
            title={tt.deleteModel}
            disabled={!info || (!info.downloaded && !info.partialBytes)}
            onClick={() => void deleteModel()}
          >
            <Trash2 aria-hidden />
          </Button>
        </div>
        <p className="text-xs text-muted-foreground">
          {models === null ? tt.loadingModels : models === "failed" ? tt.modelsFailed : tt.modelHints[model]}
        </p>
      </Field>
      <Field label={tt.style} htmlFor={ids.style}>
        <NativeSelect
          id={ids.style}
          value={preset}
          onChange={(e) => {
            const picked = CAPTION_PRESETS.find((p) => p.id === e.target.value);
            if (picked) setPreset(picked.id);
          }}
        >
          {CAPTION_PRESETS.map((p) => (
            <option key={p.id} value={p.id}>
              {localized(p.name, locale)}
            </option>
          ))}
        </NativeSelect>
      </Field>
      <div className="grid grid-cols-2 gap-3">
        <Field label={tt.maxChars} htmlFor={ids.maxChars}>
          <input
            id={ids.maxChars}
            type="number"
            min={MAX_CHARS_RANGE[0]}
            max={MAX_CHARS_RANGE[1]}
            value={maxChars}
            className="h-9 rounded-md border border-input bg-transparent px-3 text-sm tabular-nums outline-none focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50"
            onChange={(e) => {
              const value = Number(e.target.value);
              if (Number.isFinite(value)) setMaxChars(value);
            }}
          />
        </Field>
        <Field label={tt.position} htmlFor={ids.position}>
          <NativeSelect
            id={ids.position}
            value={position}
            onChange={(e) => {
              const picked = CAPTION_POSITIONS.find((p) => p === e.target.value);
              if (picked) setPosition(picked);
            }}
          >
            {CAPTION_POSITIONS.map((p) => (
              <option key={p} value={p}>
                {tt.positions[p]}
              </option>
            ))}
          </NativeSelect>
        </Field>
      </div>
      <p className="text-xs text-muted-foreground">{tt.musicHint}</p>
      {error && (
        <p role="alert" className="text-sm text-destructive">
          {error}
        </p>
      )}
      <DialogFooter>
        <Button type="button" variant="ghost" onClick={closeTranscriptionDialog}>
          {tt.cancel}
        </Button>
        <Button type="submit" disabled={!info || starting}>
          {tt.start}
        </Button>
      </DialogFooter>
    </form>
  );
}

function JobProgress({ job, model }: { job: TranscriptionJob; model: SpeechModelInfo | null }) {
  const tt = t.captions.transcription;
  const view = jobView(job, model);
  return (
    <div className="grid gap-3">
      <div className="flex items-baseline justify-between gap-2 text-sm">
        <span className="font-medium">{view.stage}</span>
        <span className="text-muted-foreground tabular-nums">
          {view.detail ?? (view.percent === null ? "" : tt.percent(view.percent))}
        </span>
      </div>
      <div
        role="progressbar"
        aria-label={tt.progressLabel}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={view.percent ?? undefined}
        className="h-2 overflow-hidden rounded-full bg-muted"
      >
        <div
          className={cn(
            "h-full bg-primary transition-[width]",
            view.percent === null && "w-1/3 animate-pulse",
          )}
          style={view.percent === null ? undefined : { width: `${view.percent}%` }}
        />
      </div>
      <p className="text-xs text-muted-foreground">{tt.keepsRunning}</p>
      <DialogFooter>
        <Button type="button" variant="ghost" onClick={closeTranscriptionDialog}>
          {tt.close}
        </Button>
        <Button type="button" variant="destructive" disabled={job.cancelling} onClick={cancelTranscription}>
          {job.cancelling ? tt.cancelling : tt.cancelJob}
        </Button>
      </DialogFooter>
    </div>
  );
}
