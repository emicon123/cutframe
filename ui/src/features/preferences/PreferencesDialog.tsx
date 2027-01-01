import { useEffect, useId, useState, type ReactNode } from "react";

import { type ClaudeExtension, commands, type McpClientConfigs, type UiLanguage } from "@/bindings";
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
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { resetPanelLayout } from "@/features/editor/layout";
import { usePreviewOccluder } from "@/features/preview/occlusion";
import { LOCALES, locale, localeFor, t, type McpClient } from "@/i18n";
import { describeError, logError } from "@/ipc/errors";
import { openDialog } from "@/lib/dialogs";
import { useAppStore } from "@/stores/appStore";
import { setTheme, type Theme, THEMES, useThemeStore } from "@/stores/themeStore";
import { type PreferencesTab, useUiStore } from "@/stores/uiStore";

import { AiClients } from "./AiClients";
import { refreshMcpStatus, setMcpEnabled, useMcpStore } from "./mcpStore";

import {
  AUTOSAVE_RANGE,
  errorField,
  type FieldErrors,
  type FormField,
  formatBytes,
  formFromPreferences,
  IMAGE_DURATION_RANGE,
  LATENCY_RANGE,
  type Preferences,
  preferencesFromForm,
  type PreferencesForm,
  type SecondsRange,
  secondsErrorText,
  TRANSITION_DURATION_RANGE,
  validateForm,
  VIDEO_CACHE_LIMIT_RANGE,
  videoCacheLimitErrorText,
} from "./preferences";
import {
  clearCache,
  loadPreferences,
  refreshCacheInfo,
  savePreferences,
  usePreferencesStore,
} from "./preferencesStore";

const TABS: readonly PreferencesTab[] = [
  "general",
  "editing",
  "audio",
  "performance",
  "integrations",
  "cache",
  "shortcuts",
];

/** The tab that shows each validated field, so a rejected Save can switch to it. */
const FIELD_TAB: Readonly<Record<FormField, PreferencesTab>> = {
  autosaveSeconds: "general",
  imageSeconds: "editing",
  transitionSeconds: "editing",
  latencyMs: "audio",
  videoCacheLimitGb: "cache",
};

const LANGUAGES: readonly UiLanguage[] = ["system", "en", "pl"];

/**
 * Edit → Preferences… (design `preferences.md` §2). Save sends the whole preferences object; the
 * cache folder and Clear cache act at once. Not an undo step. Hides the native preview while open.
 */
export function PreferencesDialog() {
  const open = useUiStore((s) => s.preferencesOpen);
  const setOpen = useUiStore((s) => s.setPreferencesOpen);
  const preferences = usePreferencesStore((s) => s.preferences);
  const [loadFailed, setLoadFailed] = useState(false);
  usePreviewOccluder(open);

  // Normally loaded at startup; this covers a dialog opened before that finished or after it failed.
  useEffect(() => {
    if (!open || usePreferencesStore.getState().preferences) return;
    let current = true;
    void loadPreferences().then((loaded) => {
      if (current) setLoadFailed(loaded === null);
    });
    return () => {
      current = false;
    };
  }, [open]);

  return (
    <Dialog open={open} onOpenChange={setOpen}>
      {/* Header, tabs and buttons stay on screen; only the tab body scrolls (a tall tab such as
          the AI connector once pushed the buttons out of a small window, leaving no way out). */}
      <DialogContent
        className="flex flex-col overflow-hidden sm:max-w-2xl"
        closeLabel={t.preferences.close}
        data-testid="preferences-dialog"
      >
        <DialogHeader>
          <DialogTitle>{t.preferences.title}</DialogTitle>
          <DialogDescription>{t.preferences.description}</DialogDescription>
        </DialogHeader>
        {/* The content unmounts on close, so the draft starts from what Rust has each time. */}
        {preferences ? (
          <PreferencesBody base={preferences} onDone={() => setOpen(false)} />
        ) : (
          <p role={loadFailed ? "alert" : "status"} className="text-sm text-muted-foreground">
            {loadFailed ? t.preferences.loadFailed : t.preferences.loading}
          </p>
        )}
      </DialogContent>
    </Dialog>
  );
}

function PreferencesBody({ base, onDone }: { base: Preferences; onDone: () => void }) {
  const [initial] = useState(() => formFromPreferences(base));
  const [form, setForm] = useState(initial);
  const [tab, setTab] = useState(() => useUiStore.getState().preferencesTab);
  const [rejected, setRejected] = useState<FormField | null>(null);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const errors = validateForm(form);

  const edit = (patch: Partial<PreferencesForm>) => {
    setForm({ ...form, ...patch });
    setRejected(null);
    setSubmitError(null);
  };

  const save = async () => {
    // `base` is the latest from Rust (a cache folder change while open is included).
    const next = preferencesFromForm(form, base, initial);
    const firstInvalid = (Object.keys(errors) as FormField[])[0];
    if (next === null) {
      if (firstInvalid) setTab(FIELD_TAB[firstInvalid]);
      return;
    }
    setPending(true);
    try {
      await savePreferences(next);
      onDone();
    } catch (error) {
      logError(error);
      const field = errorField(error);
      setRejected(field);
      if (field) setTab(FIELD_TAB[field]);
      else setSubmitError(describeError(error));
      setPending(false);
    }
  };

  return (
    <form
      className="flex min-h-0 flex-col gap-4"
      noValidate
      onSubmit={(event) => {
        event.preventDefault();
        void save();
      }}
    >
      <Tabs className="min-h-0" value={tab} onValueChange={(value) => setTab(value as PreferencesTab)}>
        {/* Wraps instead of running out of the dialog when the labels need more room. */}
        <TabsList className="h-auto w-full flex-wrap">
          {TABS.map((id) => (
            <TabsTrigger key={id} value={id} className="h-7">
              {t.preferences.tabs[id]}
            </TabsTrigger>
          ))}
        </TabsList>
        <div className="min-h-64 overflow-y-auto pt-2" data-testid="preferences-tab-body">
          <TabsContent value="general">
            <GeneralTab form={form} errors={errors} rejected={rejected} edit={edit} />
          </TabsContent>
          <TabsContent value="editing">
            <EditingTab form={form} errors={errors} rejected={rejected} edit={edit} />
          </TabsContent>
          <TabsContent value="audio">
            <AudioTab form={form} errors={errors} rejected={rejected} edit={edit} />
          </TabsContent>
          <TabsContent value="performance">
            <PerformanceTab />
          </TabsContent>
          <TabsContent value="integrations">
            <IntegrationsTab />
          </TabsContent>
          <TabsContent value="cache">
            <CacheTab base={base} form={form} errors={errors} rejected={rejected} edit={edit} />
          </TabsContent>
          <TabsContent value="shortcuts">
            <ShortcutsTab />
          </TabsContent>
        </div>
      </Tabs>

      {submitError && (
        <p role="alert" className="text-sm text-destructive">
          {submitError}
        </p>
      )}

      <DialogFooter>
        <Button type="button" variant="ghost" data-testid="preferences-cancel" onClick={onDone}>
          {t.preferences.cancel}
        </Button>
        <Button type="submit" disabled={pending} data-testid="preferences-save">
          {t.preferences.save}
        </Button>
      </DialogFooter>
    </form>
  );
}

type FormTabProps = {
  form: PreferencesForm;
  errors: FieldErrors;
  rejected: FormField | null;
  edit: (patch: Partial<PreferencesForm>) => void;
};

/** The text under a time field: a local validation hint, or Rust's rejection. */
function fieldError(
  field: FormField,
  range: SecondsRange,
  { errors, rejected }: FormTabProps,
): string | null {
  const error = errors[field];
  if (error) return secondsErrorText(error, range);
  return rejected === field ? t.preferences.fieldErrors.rejected : null;
}

function GeneralTab(props: FormTabProps) {
  const { form, edit } = props;
  const theme = useThemeStore((s) => s.theme);
  const ids = { language: useId(), theme: useId(), autosave: useId(), interval: useId() };
  return (
    <div className="grid gap-4">
      <Field label={t.preferences.general.language} htmlFor={ids.language}>
        <NativeSelect
          id={ids.language}
          data-testid="preferences-language"
          value={form.language}
          onChange={(e) => edit({ language: e.target.value as UiLanguage })}
        >
          {LANGUAGES.map((language) => (
            <option key={language} value={language}>
              {language === "system"
                ? t.preferences.general.systemLanguage(t.preferences.general.languages[localeFor("system")])
                : t.preferences.general.languages[language]}
            </option>
          ))}
        </NativeSelect>
        {localeFor(form.language) !== locale && (
          <p className="text-xs text-muted-foreground">
            {LOCALES[localeFor(form.language)].preferences.general.languageRestart}
          </p>
        )}
      </Field>

      {/* Acts at once, so the look can be judged behind the dialog; not part of the form. */}
      <Field label={t.preferences.general.theme} htmlFor={ids.theme}>
        <NativeSelect
          id={ids.theme}
          data-testid="preferences-theme"
          value={theme}
          onChange={(e) => setTheme(e.target.value as Theme)}
        >
          {THEMES.map((id) => (
            <option key={id} value={id}>
              {t.preferences.general.themes[id]}
            </option>
          ))}
        </NativeSelect>
        <p className="text-xs text-muted-foreground">{t.preferences.general.themeHint}</p>
      </Field>

      <div className="grid gap-2">
        <label htmlFor={ids.autosave} className="flex items-center gap-2 text-sm">
          <input
            id={ids.autosave}
            type="checkbox"
            className="size-4 accent-primary"
            checked={form.autosaveEnabled}
            onChange={(e) => edit({ autosaveEnabled: e.target.checked })}
          />
          {t.preferences.general.autosave}
        </label>
        {form.autosaveEnabled ? (
          <NumberInput
            id={ids.interval}
            label={t.preferences.general.autosaveInterval}
            value={form.autosaveSeconds}
            range={AUTOSAVE_RANGE}
            step={1}
            error={fieldError("autosaveSeconds", AUTOSAVE_RANGE, props)}
            onChange={(autosaveSeconds) => edit({ autosaveSeconds })}
          />
        ) : (
          <p className="text-xs text-muted-foreground">{t.preferences.general.autosaveOffHint}</p>
        )}
      </div>

      <div className="grid gap-1.5">
        <span className="text-xs text-muted-foreground">{t.preferences.general.panelLayout}</span>
        <div>
          <Button type="button" variant="outline" size="sm" onClick={resetPanelLayout}>
            {t.preferences.general.resetPanelLayout}
          </Button>
        </div>
      </div>
    </div>
  );
}

function EditingTab(props: FormTabProps) {
  const { form, edit } = props;
  const ids = { image: useId(), transition: useId() };
  return (
    <div className="grid gap-4">
      <NumberInput
        id={ids.image}
        label={t.preferences.editing.imageDuration}
        value={form.imageSeconds}
        range={IMAGE_DURATION_RANGE}
        step={0.1}
        error={fieldError("imageSeconds", IMAGE_DURATION_RANGE, props)}
        onChange={(imageSeconds) => edit({ imageSeconds })}
      />
      <NumberInput
        id={ids.transition}
        label={t.preferences.editing.transitionDuration}
        value={form.transitionSeconds}
        range={TRANSITION_DURATION_RANGE}
        step={0.1}
        error={fieldError("transitionSeconds", TRANSITION_DURATION_RANGE, props)}
        onChange={(transitionSeconds) => edit({ transitionSeconds })}
      />
      <p className="text-xs text-muted-foreground">{t.preferences.editing.hint}</p>
    </div>
  );
}

/** Recording latency correction for voiceover takes (F2.78, `audio-basics.md` §6.4). */
function AudioTab(props: FormTabProps) {
  const { form, edit } = props;
  const id = useId();
  return (
    <div className="grid gap-4">
      <NumberInput
        id={id}
        label={t.preferences.audio.latency}
        unit={t.preferences.audio.latencyUnit}
        value={form.latencyMs}
        range={LATENCY_RANGE}
        step={1}
        error={fieldError("latencyMs", LATENCY_RANGE, props)}
        testId="preferences-recording-latency"
        onChange={(latencyMs) => edit({ latencyMs })}
      />
      <p className="text-xs text-muted-foreground">{t.preferences.audio.latencyHint}</p>
    </div>
  );
}

/** Read-only GPU capability report (design `platform-integration.md` §6). */
function PerformanceTab() {
  const info = useAppStore((s) => s.info);
  const gpu = info?.gpu;
  const p = t.preferences.performance;
  const yesNo = (value: boolean) => (value ? p.yes : p.no);
  const acceleration = gpu?.videoAcceleration;

  return (
    <div className="grid gap-3 text-sm">
      {!gpu && <p className="text-muted-foreground">{p.noGpu}</p>}
      <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-1.5">
        {gpu && (
          <>
            <Row label={p.adapter}>{gpu.adapter}</Row>
            <Row label={p.backend}>{gpu.backend}</Row>
            <Row label={p.deviceType}>{t.gpu.deviceTypes[gpu.deviceType]}</Row>
            <Row label={p.driver}>{gpu.driver || p.notReported}</Row>
            <Row label={p.software}>{yesNo(gpu.software)}</Row>
            <Row label={p.presentsToWindow}>{yesNo(gpu.presentsToWindow)}</Row>
            <Row label={p.fallback}>{gpu.fallback ? t.gpu.fallbacks[gpu.fallback] : p.noFallback}</Row>
          </>
        )}
        {info && <Row label={p.previewMode}>{t.status.previewMode[info.previewMode]}</Row>}
        <Row label={p.videoAcceleration}>
          {acceleration ? (
            <>
              <span className="block">{p.decoders(acceleration.decoders.join(", ") || p.none)}</span>
              <span className="block">{p.encoders(acceleration.encoders.join(", ") || p.none)}</span>
            </>
          ) : (
            p.videoAccelerationUnknown
          )}
        </Row>
      </dl>
    </div>
  );
}

/** Limit of the video cache and what is made without asking; part of the form, sent by Save. */
function VideoCacheFields({ form, errors, rejected, edit }: FormTabProps) {
  const ids = { limit: useId(), proxies: useId(), proxiesHint: useId(), render: useId() };
  const c = t.preferences.cache;
  const error = errors.videoCacheLimitGb
    ? videoCacheLimitErrorText(errors.videoCacheLimitGb)
    : rejected === "videoCacheLimitGb"
      ? t.preferences.fieldErrors.rejected
      : null;
  return (
    <>
      <NumberInput
        id={ids.limit}
        label={c.videoLimit}
        unit={c.videoLimitUnit}
        value={form.videoCacheLimitGb}
        range={VIDEO_CACHE_LIMIT_RANGE}
        step={1}
        error={error}
        testId="preferences-video-cache-limit"
        onChange={(videoCacheLimitGb) => edit({ videoCacheLimitGb })}
      />
      <div className="grid gap-1.5">
        <label htmlFor={ids.proxies} className="flex items-center gap-2">
          <input
            id={ids.proxies}
            type="checkbox"
            className="size-4 accent-primary"
            checked={form.autoProxies}
            aria-describedby={ids.proxiesHint}
            data-testid="preferences-auto-proxies"
            onChange={(e) => edit({ autoProxies: e.target.checked })}
          />
          {c.autoProxies}
        </label>
        <p id={ids.proxiesHint} className="text-xs text-muted-foreground">
          {c.autoProxiesHint}
        </p>
      </div>
      <label htmlFor={ids.render} className="flex items-center gap-2">
        <input
          id={ids.render}
          type="checkbox"
          className="size-4 accent-primary"
          checked={form.autoRenderCache}
          data-testid="preferences-auto-render-cache"
          onChange={(e) => edit({ autoRenderCache: e.target.checked })}
        />
        {c.autoRenderCache}
      </label>
    </>
  );
}

/**
 * Cache folder, size and Clear cache, whose buttons act at once, not via Save; then the fields of
 * the video cache, which Save sends.
 */
function CacheTab({ base, ...formProps }: { base: Preferences } & FormTabProps) {
  const info = usePreferencesStore((s) => s.cacheInfo);
  const [busy, setBusy] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const c = t.preferences.cache;

  /** Runs one cache action at a time; a failure is logged and shown in the tab. */
  const act = async (action: () => Promise<unknown>) => {
    setBusy(true);
    try {
      await action();
      setError(null);
    } catch (failure) {
      logError(failure);
      setError(describeError(failure));
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => {
    let current = true;
    refreshCacheInfo().catch((failure: unknown) => {
      logError(failure);
      if (current) setError(describeError(failure));
    });
    return () => {
      current = false;
    };
  }, []);

  /** Sends the stored preferences (not the unsaved draft) with the new folder. */
  const setFolder = async (cacheDir: string | null) => {
    await savePreferences({ ...base, cacheDir });
    await refreshCacheInfo();
  };

  const change = async () => {
    const picked = await openDialog({
      directory: true,
      multiple: false,
      title: c.pickTitle,
      defaultPath: base.cacheDir ?? undefined,
    });
    if (typeof picked === "string") await setFolder(picked);
  };

  return (
    <div className="grid gap-4 text-sm">
      <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-1.5">
        <Row label={c.folder}>
          <span className="break-all select-text">{info?.path ?? "–"}</span>
        </Row>
        <Row label={c.size}>{info ? `${formatBytes(info.sizeBytes)} · ${c.files(info.files)}` : "–"}</Row>
      </dl>
      <p className="text-xs text-muted-foreground">{c.hint}</p>

      <div className="flex flex-wrap gap-2">
        <Button type="button" variant="outline" size="sm" disabled={busy} onClick={() => void act(change)}>
          {c.change}
        </Button>
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={busy || base.cacheDir === null}
          onClick={() => void act(() => setFolder(null))}
        >
          {c.resetFolder}
        </Button>
        {!confirming && (
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={busy}
            onClick={() => setConfirming(true)}
          >
            {c.clear}
          </Button>
        )}
      </div>

      {confirming && (
        <div role="group" aria-label={c.confirmClear} className="grid gap-2 rounded-md border p-3">
          <p>{c.confirmClear}</p>
          <div className="flex gap-2">
            <Button
              type="button"
              variant="destructive"
              size="sm"
              disabled={busy}
              onClick={() => {
                setConfirming(false);
                void act(clearCache);
              }}
            >
              {c.confirm}
            </Button>
            <Button type="button" variant="ghost" size="sm" onClick={() => setConfirming(false)}>
              {c.cancel}
            </Button>
          </div>
        </div>
      )}

      {error && (
        <p role="alert" className="text-destructive">
          {error}
        </p>
      )}

      <VideoCacheFields {...formProps} />
    </div>
  );
}

function ShortcutsTab() {
  const showShortcuts = useUiStore((s) => s.setShortcutsOpen);
  return (
    <div className="grid gap-3 text-sm">
      <p className="text-muted-foreground">{t.preferences.shortcuts.description}</p>
      <div>
        <Button type="button" variant="outline" size="sm" onClick={() => showShortcuts(true)}>
          {t.preferences.shortcuts.show}
        </Button>
      </div>
    </div>
  );
}

function IntegrationsTab() {
  const status = useMcpStore((s) => s.status);
  const [configs, setConfigs] = useState<McpClientConfigs | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState<string | null>(null);
  const [installing, setInstalling] = useState(false);
  const [extension, setExtension] = useState<ClaudeExtension | null>(null);
  const m = t.preferences.integrations;

  useEffect(() => {
    let current = true;
    void Promise.all([refreshMcpStatus(), commands.getMcpClientConfigs()])
      .then(([, nextConfigs]) => {
        if (current) setConfigs(nextConfigs);
      })
      .catch((failure: unknown) => {
        logError(failure);
        if (current) setError(describeError(failure));
      });
    return () => {
      current = false;
    };
  }, []);

  const attempt = async (work: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await work();
    } catch (failure) {
      logError(failure);
      setError(describeError(failure));
    } finally {
      setBusy(false);
    }
  };

  const toggle = (enabled: boolean) => attempt(() => setMcpEnabled(enabled));

  const install = () =>
    attempt(async () => {
      setInstalling(true);
      try {
        if (!status?.listening) await setMcpEnabled(true);
        setExtension(await commands.installClaudeExtension());
      } finally {
        setInstalling(false);
      }
    });

  const copy = async (id: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(id);
    } catch (failure) {
      logError(failure);
      setError(describeError(failure));
    }
  };

  const clients: { id: McpClient; hint: string; text: string }[] = configs
    ? [
        { id: "claudeDesktop", hint: m.clientHints.claudeDesktop, text: configs.claudeDesktopJson },
        { id: "claudeCode", hint: m.clientHints.claudeCode, text: configs.claudeCodeCommand },
        { id: "codex", hint: m.clientHints.codex, text: configs.codexToml },
        { id: "antigravity", hint: m.clientHints.antigravity, text: configs.antigravityJson },
      ]
    : [];

  const badge = !status ? (
    <span className="text-muted-foreground">{m.starting}</span>
  ) : status.listening ? (
    <span className="inline-flex items-center gap-1.5 font-medium text-emerald-600 dark:text-emerald-400">
      <span aria-hidden className="size-2 rounded-full bg-current" />
      {m.listening}
    </span>
  ) : status.error ? (
    <span className="text-destructive">{m.statusError(status.error)}</span>
  ) : (
    <span className="text-muted-foreground">{m.disabled}</span>
  );

  return (
    <div className="grid gap-4 text-sm">
      <p className="text-muted-foreground">{m.description}</p>

      <label className="flex items-center gap-2">
        <input
          type="checkbox"
          className="size-4 accent-primary"
          data-testid="preferences-mcp-toggle"
          checked={status?.enabled ?? false}
          disabled={busy || status === null}
          onChange={(event) => void toggle(event.target.checked)}
        />
        {m.enable}
      </label>

      <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-1.5">
        <Row label={m.status}>{badge}</Row>
        {status?.endpoint && (
          <Row label={m.endpoint}>
            <span className="font-mono text-xs break-all select-text">{status.endpoint}</span>
          </Row>
        )}
        {configs && (
          <Row label={m.executable}>
            <span className="font-mono text-xs break-all select-text">{configs.executablePath}</span>
          </Row>
        )}
      </dl>

      <p className="text-xs text-muted-foreground">{m.restartHint}</p>

      <section
        aria-label={m.extension.title}
        className="grid gap-3 rounded-md border border-primary/50 p-3"
        data-testid="preferences-mcp-extension"
      >
        <h3 className="font-medium">{m.extension.title}</h3>
        <ol className="grid list-decimal gap-1 pl-5 text-muted-foreground">
          {m.extension.steps.map((step) => (
            <li key={step}>{step}</li>
          ))}
        </ol>
        <div>
          <Button
            type="button"
            size="sm"
            disabled={busy || status === null}
            data-testid="preferences-mcp-install"
            onClick={() => void install()}
          >
            {installing ? m.extension.installing : m.extension.install}
          </Button>
        </div>
        {extension && (
          <div role="status" className="grid gap-1">
            <p className="font-medium">{extension.opened ? m.extension.opened : m.extension.notFound}</p>
            <p className="text-xs break-words text-muted-foreground select-text">
              {m.extension.manual(extension.path)}
            </p>
          </div>
        )}
        {error && (
          <p role="alert" className="text-destructive">
            {error}
          </p>
        )}
      </section>

      <AiClients />

      {configs && (
        <details>
          <summary className="cursor-pointer font-medium" data-testid="preferences-mcp-manual">
            {m.otherClients}
          </summary>
          <p className="mt-2 text-xs text-muted-foreground">{m.clientsHint}</p>
          {clients.map((client) => (
            <div key={client.id} className="mt-3 grid gap-1.5 rounded-md border p-3">
              <div className="flex items-center justify-between gap-2">
                <span className="font-medium">{m.clientNames[client.id]}</span>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  data-testid={`preferences-mcp-copy-${client.id}`}
                  onClick={() => void copy(client.id, client.text)}
                >
                  {copied === client.id ? m.copied : m.copy}
                </Button>
              </div>
              <span className="text-xs text-muted-foreground">{client.hint}</span>
              <pre className="max-h-32 overflow-auto rounded bg-muted p-2 font-mono text-xs select-text">
                {client.text}
              </pre>
            </div>
          ))}
        </details>
      )}
    </div>
  );
}

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <>
      <dt className="text-muted-foreground">{label}</dt>
      <dd className="min-w-0">{children}</dd>
    </>
  );
}

function Field({ label, htmlFor, children }: { label: string; htmlFor: string; children: ReactNode }) {
  return (
    <div className="grid gap-1.5">
      <label htmlFor={htmlFor} className="text-xs text-muted-foreground">
        {label}
      </label>
      {children}
    </div>
  );
}

function NumberInput({
  id,
  label,
  value,
  range,
  step,
  error,
  onChange,
  unit = t.preferences.seconds,
  testId,
}: {
  id: string;
  label: string;
  value: string;
  range: Pick<SecondsRange, "min" | "max">;
  step: number;
  error: string | null;
  onChange: (value: string) => void;
  /** The unit after the field; seconds by default. */
  unit?: string;
  testId?: string;
}) {
  const errorId = `${id}-error`;
  return (
    <Field label={label} htmlFor={id}>
      <div className="flex items-center gap-2">
        <Input
          id={id}
          type="number"
          inputMode="decimal"
          className="w-32"
          min={range.min}
          max={range.max}
          step={step}
          value={value}
          aria-invalid={error !== null}
          aria-describedby={error ? errorId : undefined}
          data-testid={testId}
          onChange={(e) => onChange(e.target.value)}
        />
        <span className="text-xs text-muted-foreground">{unit}</span>
      </div>
      {error && (
        <span id={errorId} className="text-xs text-destructive">
          {error}
        </span>
      )}
    </Field>
  );
}
