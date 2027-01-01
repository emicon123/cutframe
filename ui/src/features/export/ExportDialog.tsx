import { ChevronDown, CircleAlert, TriangleAlert } from "lucide-react";
import { useEffect, useId, useState } from "react";

import {
  type AudioExportFormat,
  commands,
  type ExportCheck,
  type ExportResolution,
  type ExportSettings_Deserialize,
  type ExportTarget_Deserialize,
  type MediaId,
  type ProjectView,
  type StillFormat,
  type VideoCodec,
} from "@/bindings";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { NativeSelect } from "@/components/ui/native-select";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { burnInSummary } from "@/features/captions/captions";
import { missingLutsInUse } from "@/features/looks/looks";
import { openRelink } from "@/features/media-bin/relinkStore";
import { cancelCutout, prepareCutouts } from "@/features/cutout/cutoutActions";
import { CutoutConsentDialog } from "@/features/cutout/CutoutConsentDialog";
import { useCutoutStore } from "@/features/cutout/cutoutStore";
import { InlineJobProgress } from "@/features/jobs/InlineJobProgress";
import { usePreviewOccluder } from "@/features/preview/occlusion";
import { jobStageText, t } from "@/i18n";
import { describeError, isIpcError, logError } from "@/ipc/errors";
import { openDialog } from "@/lib/dialogs";
import { formatFrameRate, formatTimecode } from "@/lib/time";
import { cn } from "@/lib/utils";
import { playheadStore } from "@/stores/playheadStore";
import { useProjectStore } from "@/stores/projectStore";
import { cancelFaces, findFaces } from "@/features/retouch/retouchActions";
import { useFaceStore } from "@/features/retouch/retouchStore";
import { timelineViewStore } from "@/stores/timelineViewStore";

import {
  clipName,
  closeExportDialog,
  mediaName,
  setCapabilities,
  startExportJob,
  useExportStore,
} from "./exportStore";
import { defaultExportFolder, rememberFolder } from "./folder";
import { Field } from "./Field";
import { PresetField } from "./PresetField";
import { presetLabel, type VideoChoice } from "./presets";
import { CoverFields, RangeFields } from "./RangeCoverFields";
import {
  AUDIO_FORMATS,
  availableEncoders,
  buildRequest,
  EXPORT_KINDS,
  type ExportForm,
  exportFileName,
  type ExportKind,
  fixedRateOptions,
  frameRateValue,
  hevcAvailable,
  initialForm,
  inOutRange,
  parseFrameRateValue,
  parseMbps,
  projectExportRate,
  QUALITIES,
  RESOLUTIONS,
  STILL_FORMATS,
  targetExtension,
  usesExportSlot,
  withCodec,
  withTarget,
} from "./settings";
import { freeSpaceText, type IssueView, issueViews, summaryLine } from "./summary";
import { readUserPresets, savedChoices } from "./userPresets";
import { VideoDetails } from "./VideoDetails";

/** `checkExport` runs this long after the last change (export.md §7). */
export const CHECK_DEBOUNCE_MS = 150;

const CODECS: readonly VideoCodec[] = ["h264", "hevc"];

/**
 * File → Export… (export.md §2, §7): a video, the audio only or the current frame (task 0400),
 * with built-in and saved presets, a range for video and audio and a cover for video
 * (export-extended.md §2, task 0650).
 * Hides the native preview while open (ADR-0005 §4); the form mounts with the dialog, so it starts
 * from the project, the playhead and the remembered folder each time.
 */
export function ExportDialog() {
  const open = useExportStore((s) => s.dialogOpen);
  const project = useProjectStore((s) => (open ? (s.state?.project ?? null) : null));
  usePreviewOccluder(open);

  return (
    <Dialog open={open && project !== null} onOpenChange={(next) => !next && closeExportDialog()}>
      <DialogContent
        className="max-h-[calc(100vh-2rem)] overflow-y-auto sm:max-w-xl"
        closeLabel={t.export.close}
        data-testid="export-dialog"
      >
        <DialogHeader>
          <DialogTitle>{t.export.title}</DialogTitle>
          <DialogDescription>{t.export.description}</DialogDescription>
        </DialogHeader>
        {project && <ExportFormView project={project} />}
      </DialogContent>
    </Dialog>
  );
}

/** A `checkExport` answer, with the target it was asked for (the summary is worded per target). */
type Checked =
  { key: string; target: ExportTarget_Deserialize; check: ExportCheck } | { key: string; error: unknown };

function ExportFormView({ project }: { project: ProjectView }) {
  const capabilities = useExportStore((s) => s.capabilities);
  // A running video or audio export holds the slot: only a frame can be exported beside it.
  const slotBusy = useExportStore((s) => s.job !== null);
  const revision = useProjectStore((s) => s.state?.revision ?? 0);
  const [form, setForm] = useState<ExportForm>(() =>
    initialForm(
      project.name,
      project.settings,
      "",
      playheadStore.getState().time,
      useExportStore.getState().job === null ? "video" : "still",
      inOutRange(timelineViewStore.getState().range, project.duration) ?? { kind: "whole" },
    ),
  );
  const [customOpen, setCustomOpen] = useState(false);
  const [userPresets, setUserPresets] = useState(readUserPresets);
  const [checked, setChecked] = useState<Checked | null>(null);
  const [replaceKey, setReplaceKey] = useState<string | null>(null);
  const [starting, setStarting] = useState(false);
  const [startError, setStartError] = useState<string | null>(null);
  const ids = {
    audioFormat: useId(),
    stillFormat: useId(),
    name: useId(),
    folder: useId(),
    resolution: useId(),
    rate: useId(),
    codec: useId(),
    quality: useId(),
    bitrate: useId(),
    encoder: useId(),
  };

  // The session's probe starts with the first call; its result also arrives as an event.
  useEffect(() => {
    commands.getExportCapabilities().then(setCapabilities, logError);
  }, []);

  useEffect(() => {
    let live = true;
    void defaultExportFolder().then((folder) => {
      if (live) setForm((f) => (f.folder === "" ? { ...f, folder } : f));
    });
    return () => {
      live = false;
    };
  }, []);

  const cutouts = useCutoutStore((s) => s.revision);

  const request = buildRequest(form);
  const requestKey = request.ok ? JSON.stringify(request.settings) : null;

  // Debounced; a newer change or the dialog closing drops an answer still in flight. The project
  // revision (a relink, media going offline), the probe finishing and a cutout that got ready re-check
  // the same settings.
  useEffect(() => {
    if (requestKey === null) return;
    let live = true;
    const timer = window.setTimeout(() => {
      const settings = JSON.parse(requestKey) as ExportSettings_Deserialize;
      commands.checkExport(settings).then(
        (check) => live && setChecked({ key: requestKey, target: settings.target, check }),
        (error: unknown) => live && setChecked({ key: requestKey, error }),
      );
    }, CHECK_DEBOUNCE_MS);
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
  }, [requestKey, revision, capabilities?.probed, cutouts]);

  const current = checked !== null && checked.key === requestKey ? checked : null;
  // An older answer stays (dimmed) while the next check runs, but only one for the same target.
  const shown = checked && "check" in checked && checked.target.kind === form.kind ? checked : null;
  const check = shown?.check ?? null;
  const checkError = current && "error" in current ? current.error : null;
  const currentCheck = current && "check" in current ? current.check : null;
  const label = presetLabel(form.video, form.preset, savedChoices(userPresets), parseMbps(form.customMbps));
  const confirming = replaceKey !== null && replaceKey === requestKey;
  const busy = slotBusy && usesExportSlot(form.kind);
  const canStart = request.ok && currentCheck !== null && currentCheck.canStart && !starting && !busy;
  const extension = targetExtension(form);
  const fileName = exportFileName(form.name, extension);

  const setVideo = (video: VideoChoice) => setForm((f) => ({ ...f, video }));

  const start = async (overwrite: boolean) => {
    if (!request.ok || requestKey === null) return;
    setStarting(true);
    setStartError(null);
    try {
      await startExportJob(request.settings, overwrite);
      rememberFolder(form.folder);
      closeExportDialog();
    } catch (error) {
      setStarting(false);
      if (isIpcError(error) && error.kind === "fileExists") {
        // The file appeared after the last check: ask now.
        setReplaceKey(requestKey);
        return;
      }
      logError(error);
      setStartError(describeError(error));
    }
  };

  const submit = () => {
    if (!canStart) return;
    if (confirming) {
      void start(true);
    } else if (currentCheck.issues.some((issue) => issue.kind === "fileExists")) {
      setReplaceKey(requestKey);
    } else {
      void start(false);
    }
  };

  const browse = async () => {
    try {
      const folder = await openDialog({
        directory: true,
        multiple: false,
        title: t.export.browseTitle,
        defaultPath: form.folder.trim() || undefined,
      });
      if (folder !== null) setForm((f) => ({ ...f, folder }));
    } catch (error) {
      logError(error);
      setStartError(describeError(error));
    }
  };

  const relink = (media: MediaId) => {
    closeExportDialog();
    openRelink(media);
  };

  const fieldError = !request.ok ? t.export.formErrors[request.error] : null;
  const projectRate = projectExportRate(project.settings.frameRate);
  const hevc = hevcAvailable(capabilities);
  const encoders = availableEncoders(capabilities, form.video.codec);
  const autoEncoder = form.video.encoder === null ? (currentCheck?.encoder ?? null) : null;
  const issues = check ? issueViews(check, form.kind === "video" ? label : null, mediaName, clipName) : [];

  return (
    <form
      className="grid gap-4"
      noValidate
      onSubmit={(event) => {
        event.preventDefault();
        submit();
      }}
    >
      <Tabs
        value={form.kind}
        onValueChange={(kind) => setForm((f) => withTarget(f, { kind: kind as ExportKind }))}
      >
        <TabsList aria-label={t.export.target} className="w-full">
          {EXPORT_KINDS.map((kind) => (
            <TabsTrigger key={kind} value={kind} data-testid={`export-target-${kind}`}>
              {t.export.targets[kind]}
            </TabsTrigger>
          ))}
        </TabsList>
      </Tabs>

      {form.kind === "video" && (
        <PresetField
          form={form}
          label={label}
          presets={userPresets}
          onPresetsChange={setUserPresets}
          onFormChange={setForm}
          onCustom={() => setCustomOpen(true)}
        />
      )}

      {form.kind === "audio" && (
        <Field label={t.export.format} htmlFor={ids.audioFormat}>
          <NativeSelect
            id={ids.audioFormat}
            value={form.audioFormat}
            onChange={(e) =>
              setForm((f) => withTarget(f, { audioFormat: e.target.value as AudioExportFormat }))
            }
          >
            {AUDIO_FORMATS.map((format) => (
              <option key={format} value={format}>
                {t.export.audioFormatOptions[format]}
              </option>
            ))}
          </NativeSelect>
        </Field>
      )}

      {form.kind === "still" && (
        <div className="grid grid-cols-2 gap-3">
          <Field label={t.export.format} htmlFor={ids.stillFormat}>
            <NativeSelect
              id={ids.stillFormat}
              value={form.stillFormat}
              onChange={(e) => setForm((f) => withTarget(f, { stillFormat: e.target.value as StillFormat }))}
            >
              {STILL_FORMATS.map((format) => (
                <option key={format} value={format}>
                  {t.export.stillFormatOptions[format]}
                </option>
              ))}
            </NativeSelect>
          </Field>
          <div className="grid gap-1.5">
            <span className="text-xs text-muted-foreground">{t.export.frame}</span>
            <span className="flex h-9 items-center text-sm tabular-nums">
              {t.export.frameAtPlayhead(formatTimecode(form.stillTime, project.settings.frameRate))}
            </span>
          </div>
        </div>
      )}

      {form.kind !== "still" && (
        <RangeFields
          range={form.range}
          duration={project.duration}
          rate={project.settings.frameRate}
          inOut={inOutRange(timelineViewStore.getState().range, project.duration)}
          onChange={(range) => setForm((f) => ({ ...f, range }))}
        />
      )}

      <Field label={t.export.fileName} htmlFor={ids.name}>
        <div className="flex items-center gap-1.5">
          <Input
            id={ids.name}
            data-testid="export-file-name"
            value={form.name}
            spellCheck={false}
            aria-invalid={request.ok ? undefined : request.error === "name"}
            onChange={(e) => setForm((f) => ({ ...f, name: e.target.value }))}
          />
          <span className="text-muted-foreground">{extension}</span>
        </div>
      </Field>

      <Field label={t.export.folder} htmlFor={ids.folder}>
        <div className="flex gap-2">
          <Input
            id={ids.folder}
            data-testid="export-folder"
            value={form.folder}
            spellCheck={false}
            aria-invalid={request.ok ? undefined : request.error === "folder"}
            onChange={(e) => setForm((f) => ({ ...f, folder: e.target.value }))}
          />
          <Button type="button" variant="outline" data-testid="export-browse" onClick={() => void browse()}>
            {t.export.browse}
          </Button>
        </div>
      </Field>

      {form.kind === "video" && (
        <CoverFields
          cover={form.cover}
          range={form.range}
          rate={project.settings.frameRate}
          onChange={(cover) => setForm((f) => ({ ...f, cover }))}
          onError={setStartError}
        />
      )}

      {form.kind === "video" && (
        <VideoDetails details={project.metadata} partOnly={form.range.kind !== "whole"} />
      )}

      {form.kind === "video" && (
        <div className="grid gap-3">
          <button
            type="button"
            aria-expanded={customOpen}
            data-testid="export-custom-toggle"
            onClick={() => setCustomOpen((o) => !o)}
            className="flex w-fit items-center gap-1 rounded-sm text-sm text-muted-foreground hover:text-foreground focus-visible:ring-1 focus-visible:ring-ring focus-visible:outline-none"
          >
            <ChevronDown
              className={cn("size-4 transition-transform", !customOpen && "-rotate-90")}
              aria-hidden
            />
            {t.export.custom}
          </button>
          {customOpen && (
            <div className="grid grid-cols-2 gap-3">
              <Field label={t.export.resolution} htmlFor={ids.resolution}>
                <NativeSelect
                  id={ids.resolution}
                  data-testid="export-resolution"
                  value={form.video.resolution}
                  onChange={(e) =>
                    setVideo({ ...form.video, resolution: e.target.value as ExportResolution })
                  }
                >
                  {RESOLUTIONS.map((r) => (
                    <option key={r} value={r}>
                      {t.export.resolutions[r]}
                    </option>
                  ))}
                </NativeSelect>
              </Field>
              <Field label={t.export.frameRate} htmlFor={ids.rate}>
                <NativeSelect
                  id={ids.rate}
                  data-testid="export-frame-rate"
                  value={frameRateValue(form.video.frameRate)}
                  onChange={(e) =>
                    setVideo({ ...form.video, frameRate: parseFrameRateValue(e.target.value) })
                  }
                >
                  <option value={frameRateValue(null)}>
                    {t.export.projectRate(formatFrameRate(projectRate))}
                  </option>
                  {fixedRateOptions(project.settings.frameRate).map((rate) => (
                    <option key={frameRateValue(rate)} value={frameRateValue(rate)}>
                      {formatFrameRate(rate)}
                    </option>
                  ))}
                </NativeSelect>
              </Field>
              <Field label={t.export.codec} htmlFor={ids.codec}>
                <NativeSelect
                  id={ids.codec}
                  data-testid="export-codec"
                  value={form.video.codec}
                  onChange={(e) =>
                    setVideo(withCodec(form.video, e.target.value as VideoCodec, capabilities))
                  }
                >
                  {CODECS.map((codec) => (
                    <option key={codec} value={codec} disabled={codec === "hevc" && !hevc}>
                      {codec === "hevc" && !hevc ? t.export.hevcUnavailable : t.export.codecs[codec]}
                    </option>
                  ))}
                </NativeSelect>
              </Field>
              <Field label={t.export.quality} htmlFor={ids.quality}>
                <NativeSelect
                  id={ids.quality}
                  value={form.video.quality}
                  onChange={(e) =>
                    setVideo({ ...form.video, quality: e.target.value as VideoChoice["quality"] })
                  }
                >
                  {QUALITIES.map((q) => (
                    <option key={q} value={q}>
                      {t.export.qualities[q]}
                    </option>
                  ))}
                </NativeSelect>
              </Field>
              <Field label={t.export.encoder} htmlFor={ids.encoder}>
                <NativeSelect
                  id={ids.encoder}
                  value={form.video.encoder ?? "auto"}
                  onChange={(e) =>
                    setVideo({
                      ...form.video,
                      encoder: e.target.value === "auto" ? null : (e.target.value as VideoChoice["encoder"]),
                    })
                  }
                >
                  <option value="auto">
                    {autoEncoder
                      ? t.export.automaticWith(t.export.encoders[autoEncoder])
                      : t.export.automatic}
                  </option>
                  {encoders.map((encoder) => (
                    <option key={encoder} value={encoder}>
                      {t.export.encoders[encoder]}
                    </option>
                  ))}
                </NativeSelect>
              </Field>
              {form.video.quality === "custom" && (
                <Field label={t.export.customBitrate} htmlFor={ids.bitrate}>
                  <Input
                    id={ids.bitrate}
                    inputMode="decimal"
                    value={form.customMbps}
                    aria-invalid={request.ok ? undefined : request.error === "bitrate"}
                    onChange={(e) => setForm((f) => ({ ...f, customMbps: e.target.value }))}
                  />
                </Field>
              )}
              {!capabilities?.probed && (
                <p className="col-span-2 text-xs text-muted-foreground">{t.export.probing}</p>
              )}
              {form.video.codec === "hevc" && (
                <p className="col-span-2 text-xs text-muted-foreground">{t.export.hevcHint}</p>
              )}
            </div>
          )}
        </div>
      )}

      <section
        aria-live="polite"
        data-testid="export-summary"
        className="grid min-h-12 gap-1.5 rounded-md border bg-muted/40 p-3 text-sm"
      >
        {fieldError ? (
          <p className="text-destructive">{fieldError}</p>
        ) : checkError !== null ? (
          <p className="text-destructive">
            {checkErrorText(checkError, form.kind === "video" && form.video.quality === "custom")}
          </p>
        ) : shown ? (
          <>
            <p className={cn("tabular-nums", current === null && "text-muted-foreground")}>
              {summaryLine(shown.check, shown.target, project.settings)}
            </p>
            {freeSpaceText(shown.check) && (
              <p className="text-xs text-muted-foreground">{freeSpaceText(shown.check)}</p>
            )}
          </>
        ) : (
          <p className="text-muted-foreground">{t.export.checking}</p>
        )}
        {form.kind === "video" && <CaptionsLine project={project} />}
        {form.kind !== "audio" && <MissingLutsLine project={project} />}
        {busy && <p className="text-xs text-muted-foreground">{t.export.slotBusy}</p>}
        {!fieldError && checkError === null && issues.length > 0 && (
          <ul className="grid gap-1">
            {issues.map((issue) => (
              <IssueRow key={issue.key} issue={issue} onRelink={relink} />
            ))}
          </ul>
        )}
        {check?.issues.some((issue) => issue.kind === "cutoutNotReady") && <PrepareCutouts />}
        {check?.issues.some((issue) => issue.kind === "facesNotReady") && <FindFaces />}
      </section>
      <CutoutConsentDialog inExport />

      {startError && (
        <p role="alert" className="text-sm text-destructive">
          {startError}
        </p>
      )}

      <DialogFooter className="items-center">
        {confirming ? (
          <>
            <p role="alert" className="mr-auto text-sm">
              {t.export.replaceQuestion(fileName)}
            </p>
            <Button type="button" variant="ghost" onClick={() => setReplaceKey(null)}>
              {t.export.back}
            </Button>
            <Button type="submit" variant="destructive" disabled={!canStart} data-testid="export-replace">
              {t.export.replace}
            </Button>
          </>
        ) : (
          <>
            <Button type="button" variant="ghost" data-testid="export-cancel" onClick={closeExportDialog}>
              {t.export.cancel}
            </Button>
            <Button type="submit" disabled={!canStart} data-testid="export-start">
              {t.export.start}
            </Button>
          </>
        )}
      </DialogFooter>
    </form>
  );
}

/**
 * F3.06: whether the video gets captions. Read-only: visible caption tracks are always burned in,
 * hidden ones never (design `captions.md` §2). Nothing shows without caption tracks.
 */
function CaptionsLine({ project }: { project: ProjectView }) {
  const { burned, hidden } = burnInSummary(project.tracks);
  if (burned === 0 && hidden === 0) return null;
  const text = burned > 0 ? t.captions.burnIn.burned(burned) : t.captions.burnIn.hidden;
  return (
    <p className="text-xs text-muted-foreground" title={t.captions.burnIn.hint}>
      {text}
    </p>
  );
}

/**
 * F2.36: LUTs some clip uses whose file is missing. Never a blocker: the export renders those
 * clips without the LUT, as the preview does (addendum §B).
 */
function MissingLutsLine({ project }: { project: ProjectView }) {
  const count = missingLutsInUse(project).length;
  if (count === 0) return null;
  return (
    <p className="flex items-start gap-1.5 text-xs" data-testid="export-missing-luts">
      <TriangleAlert className="mt-0.5 size-4 shrink-0 text-warning" aria-hidden />
      <span className="flex-1">{t.export.missingLuts(count)}</span>
    </p>
  );
}

/** Prepares every cutout of the project from here; the dialog checks again when they are ready. */
function PrepareCutouts() {
  const job = useCutoutStore((s) => s.job);
  const tc = t.inspector.cutout;
  if (job)
    return (
      <InlineJobProgress
        label={job.stage === "downloadingModel" ? jobStageText(job.stage) : tc.running}
        progress={job.progress}
        cancelling={job.cancelling}
        onCancel={cancelCutout}
        testId="export-cutout-progress"
      />
    );
  return (
    <div className="grid justify-items-start gap-1">
      <Button
        type="button"
        variant="outline"
        size="xs"
        data-testid="export-prepare-cutouts"
        onClick={() => void prepareCutouts([])}
      >
        {tc.prepareAll}
      </Button>
      <p className="text-xs text-muted-foreground">{tc.duration}</p>
    </div>
  );
}

function FindFaces() {
  const job = useFaceStore((s) => s.job);
  const tr = t.inspector.retouch;
  if (job)
    return (
      <InlineJobProgress
        label={tr.running}
        progress={job.progress}
        cancelling={job.cancelling}
        onCancel={cancelFaces}
        testId="export-faces-progress"
      />
    );
  return (
    <div>
      <Button
        type="button"
        variant="outline"
        size="xs"
        data-testid="export-find-faces"
        onClick={() => void findFaces([])}
      >
        {tr.find}
      </Button>
    </div>
  );
}

function IssueRow({ issue, onRelink }: { issue: IssueView; onRelink: (media: MediaId) => void }) {
  const media = issue.relink;
  return (
    <li className="flex items-start gap-1.5" data-testid="export-issue" data-issue={issue.key}>
      {issue.tone === "error" ? (
        <CircleAlert className="mt-0.5 size-4 shrink-0 text-destructive" aria-hidden />
      ) : (
        <TriangleAlert className="mt-0.5 size-4 shrink-0 text-warning" aria-hidden />
      )}
      <span className="flex-1">{issue.text}</span>
      {media !== undefined && (
        <Button type="button" variant="outline" size="xs" onClick={() => onRelink(media)}>
          {t.export.relink}
        </Button>
      )}
    </li>
  );
}

/**
 * A rejected `checkExport`: `invalidEdit` is a custom bitrate out of range for a video (for a still
 * only a time beyond ±2^53 flicks, which the playhead never is).
 */
function checkErrorText(error: unknown, customBitrate: boolean): string {
  if (isIpcError(error) && error.kind === "invalidEdit" && customBitrate) return t.export.bitrateRange;
  return t.export.checkFailed;
}
