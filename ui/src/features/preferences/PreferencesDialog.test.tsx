import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  type CacheInfo,
  type AiClient,
  type AiClientState,
  type McpClientConfigs,
  type McpStatus_Serialize,
  mockCommands,
  type MockCommandHandlers,
} from "@/bindings";
import { t } from "@/i18n";
import { pl } from "@/i18n/pl";
import { FLICKS_PER_SECOND } from "@/lib/time";
import { useAppStore } from "@/stores/appStore";
import { setTheme } from "@/stores/themeStore";
import { useToastStore } from "@/stores/toastStore";
import { useUiStore } from "@/stores/uiStore";

import { useMcpStore } from "./mcpStore";
import type { Preferences } from "./preferences";
import { PreferencesDialog } from "./PreferencesDialog";
import { usePreferencesStore } from "./preferencesStore";

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
// The AI connector tab subscribes to `mcp-status-changed`; without Tauri the real listener fails.
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(() => undefined)),
}));

const stored: Preferences = {
  schemaVersion: 6,
  autosaveInterval: 60 * FLICKS_PER_SECOND,
  defaultImageDuration: 5 * FLICKS_PER_SECOND,
  defaultTransitionDuration: FLICKS_PER_SECOND / 2,
  language: "en",
  cacheDir: null,
  favoriteEffects: [],
  recordingInput: null,
  recordingChannel: "mix",
  recordingCountdown: true,
  recordingTimelineSound: true,
  recordingLatency: 0,
  recordingPlayTimeline: true,
  useProxies: true,
  autoProxies: true,
  autoRenderCache: true,
  videoCacheLimitGb: 20,
};

const cache = (sizeBytes: string, files: number): CacheInfo => ({
  path: "C:\\Users\\me\\AppData\\Local\\app.cutframe.editor\\cutframe-cache",
  sizeBytes,
  files,
});

function setup(handlers: Partial<MockCommandHandlers> = {}) {
  const sent: Preferences[] = [];
  mockCommands({
    getPreferences: () => stored,
    getCacheInfo: () => cache("1536", 2),
    setPreferences: ({ preferences }) => {
      const full = { ...stored, ...preferences };
      sent.push(full);
      return full;
    },
    ...handlers,
  });
  useMcpStore.setState({ status: null });
  useUiStore.setState({ preferencesOpen: true });
  render(<PreferencesDialog />);
  return sent;
}

/** Radix tabs switch on mouse down, not on click. */
const openTab = async (name: string) => fireEvent.mouseDown(await screen.findByRole("tab", { name }));

beforeEach(() => {
  usePreferencesStore.setState({ preferences: stored, cacheInfo: null });
});

afterEach(() => {
  useUiStore.setState({ preferencesOpen: false, shortcutsOpen: false });
  useAppStore.setState({ previewOccluders: 0, info: null });
  vi.mocked(openDialog).mockReset();
  vi.restoreAllMocks();
});

describe("PreferencesDialog", () => {
  it("hides the preview while open", async () => {
    setup();
    await screen.findByRole("dialog");
    expect(useAppStore.getState().previewOccluders).toBe(1);
  });

  it("Save sends the full preferences in flicks and closes", async () => {
    const sent = setup();
    fireEvent.change(await screen.findByLabelText(t.preferences.general.autosaveInterval), {
      target: { value: "120" },
    });
    await openTab(t.preferences.tabs.editing);
    fireEvent.change(await screen.findByLabelText(t.preferences.editing.imageDuration), {
      target: { value: "2.5" },
    });
    fireEvent.click(screen.getByRole("button", { name: t.preferences.save }));

    await waitFor(() => expect(useUiStore.getState().preferencesOpen).toBe(false));
    expect(sent).toEqual([
      {
        ...stored,
        autosaveInterval: 120 * FLICKS_PER_SECOND,
        defaultImageDuration: 2.5 * FLICKS_PER_SECOND,
      },
    ]);
    expect(usePreferencesStore.getState().preferences?.autosaveInterval).toBe(120 * FLICKS_PER_SECOND);
  });

  it("offers the system language, English and Polish, and says a new one needs a restart", async () => {
    const sent = setup();
    const select = await screen.findByLabelText(t.preferences.general.language);
    expect([...(select as HTMLSelectElement).options].map((option) => option.value)).toEqual([
      "system",
      "en",
      "pl",
    ]);
    expect(screen.getByRole("option", { name: "System language (English)" })).toBeDefined();
    expect(screen.queryByText(pl.preferences.general.languageRestart)).toBeNull();

    fireEvent.change(select, { target: { value: "pl" } });
    // In the language picked, so it can be read by whoever picked it.
    expect(screen.getByText(pl.preferences.general.languageRestart)).toBeDefined();
    fireEvent.click(screen.getByRole("button", { name: t.preferences.save }));

    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.language).toBe("pl");
    await waitFor(() =>
      expect(useToastStore.getState().toasts.map((toast) => toast.text)).toContain(
        pl.preferences.general.languageRestart,
      ),
    );
  });

  it("switches the theme at once and keeps it, without Save", async () => {
    const sent = setup();
    fireEvent.change(await screen.findByLabelText(t.preferences.general.theme), {
      target: { value: "classic" },
    });
    expect(document.documentElement.dataset.theme).toBe("classic");
    expect(window.localStorage.getItem("ui.theme.v1")).toBe("classic");
    expect(sent).toEqual([]);
    setTheme("kosmos");
    expect(document.documentElement.dataset.theme).toBe("kosmos");
  });

  it("sends null when autosave is switched off", async () => {
    const sent = setup();
    fireEvent.click(await screen.findByLabelText(t.preferences.general.autosave));
    expect(screen.getByText(t.preferences.general.autosaveOffHint)).toBeDefined();
    fireEvent.click(screen.getByRole("button", { name: t.preferences.save }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.autosaveInterval).toBeNull();
  });

  it("keeps the dialog open and marks the field Rust rejected", async () => {
    const rejection = "defaultTransitionDuration is out of range";
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    setup({
      // Tauri rejects a failed command with the serialized `IpcError` itself, not an `Error`.
      // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- see above
      setPreferences: () => Promise.reject({ kind: "invalidEdit", message: rejection }),
    });
    fireEvent.click(await screen.findByRole("button", { name: t.preferences.save }));

    // The dialog switches to the tab of the rejected field.
    expect(await screen.findByText(t.preferences.fieldErrors.rejected)).toBeDefined();
    expect(screen.getByLabelText(t.preferences.editing.transitionDuration)).toHaveProperty(
      "ariaInvalid",
      "true",
    );
    expect(useUiStore.getState().preferencesOpen).toBe(true);
  });

  it("does not send an invalid value and shows the hint on its tab", async () => {
    const sent = setup();
    await openTab(t.preferences.tabs.editing);
    fireEvent.change(await screen.findByLabelText(t.preferences.editing.transitionDuration), {
      target: { value: "20" },
    });
    expect(screen.getByText(t.preferences.fieldErrors.outOfRange("0.1", "10"))).toBeDefined();
    await openTab(t.preferences.tabs.general);
    fireEvent.click(screen.getByRole("button", { name: t.preferences.save }));
    expect(await screen.findByLabelText(t.preferences.editing.transitionDuration)).toBeDefined();
    expect(sent).toEqual([]);
  });

  it("Cancel drops the draft", async () => {
    const sent = setup();
    fireEvent.change(await screen.findByLabelText(t.preferences.general.autosaveInterval), {
      target: { value: "300" },
    });
    fireEvent.click(screen.getByRole("button", { name: t.preferences.cancel }));
    await waitFor(() => expect(useUiStore.getState().preferencesOpen).toBe(false));
    expect(sent).toEqual([]);
  });

  it("loads the preferences when opened before startup loaded them", async () => {
    usePreferencesStore.setState({ preferences: null });
    setup();
    expect(await screen.findByLabelText(t.preferences.general.autosaveInterval)).toHaveProperty(
      "value",
      "60",
    );
  });

  it("opens the shortcut reference from the Shortcuts tab", async () => {
    setup();
    await openTab(t.preferences.tabs.shortcuts);
    fireEvent.click(await screen.findByRole("button", { name: t.preferences.shortcuts.show }));
    expect(useUiStore.getState().shortcutsOpen).toBe(true);
  });

  it("shows the GPU report on the Performance tab", async () => {
    useAppStore.setState({
      info: {
        version: "0.1.0",
        previewMode: "native",
        gpu: {
          adapter: "Microsoft Basic Render Driver",
          backend: "Dx12",
          software: true,
          deviceType: "software",
          driver: "",
          presentsToWindow: true,
          fallback: "noHardwareAdapter",
          videoAcceleration: null,
        },
      },
    });
    setup();
    await openTab(t.preferences.tabs.performance);
    expect(await screen.findByText("Microsoft Basic Render Driver")).toBeDefined();
    expect(screen.getByText(t.gpu.deviceTypes.software)).toBeDefined();
    expect(screen.getByText(t.gpu.fallbacks.noHardwareAdapter)).toBeDefined();
    expect(screen.getByText(t.preferences.performance.notReported)).toBeDefined();
    expect(screen.getByText(t.preferences.performance.videoAccelerationUnknown)).toBeDefined();
  });
});

describe("Cache tab", () => {
  it("saves the video cache limit and the two automatic options", async () => {
    const sent = setup();
    await openTab(t.preferences.tabs.cache);
    const limit = await screen.findByTestId("preferences-video-cache-limit");
    expect(limit).toHaveProperty("value", "20");
    fireEvent.change(limit, { target: { value: "50" } });
    fireEvent.click(screen.getByTestId("preferences-auto-proxies"));
    fireEvent.click(screen.getByTestId("preferences-auto-render-cache"));
    expect(sent).toEqual([]);
    fireEvent.click(screen.getByTestId("preferences-save"));
    await waitFor(() =>
      expect(sent).toEqual([
        { ...stored, videoCacheLimitGb: 50, autoProxies: false, autoRenderCache: false },
      ]),
    );
  });

  it("leads back to a limit out of range instead of sending it", async () => {
    const sent = setup();
    await openTab(t.preferences.tabs.cache);
    fireEvent.change(await screen.findByTestId("preferences-video-cache-limit"), { target: { value: "2" } });
    expect(screen.getByText(t.preferences.cache.videoLimitRange("5", "500"))).toBeDefined();
    await openTab(t.preferences.tabs.general);
    fireEvent.click(screen.getByTestId("preferences-save"));
    expect(await screen.findByTestId("preferences-video-cache-limit")).toHaveProperty("ariaInvalid", "true");
    expect(sent).toEqual([]);
  });

  it("shows the size and clears the cache after confirming", async () => {
    let cleared = 0;
    setup({
      clearCache: () => {
        cleared += 1;
        return cache("0", 0);
      },
    });
    await openTab(t.preferences.tabs.cache);
    expect(
      await screen.findByText(`${t.units.scaled("1.5", "KB")} · ${t.preferences.cache.files(2)}`),
    ).toBeDefined();

    fireEvent.click(screen.getByRole("button", { name: t.preferences.cache.clear }));
    expect(cleared).toBe(0);
    fireEvent.click(screen.getByRole("button", { name: t.preferences.cache.confirm }));
    expect(await screen.findByText(`${t.units.bytes("0")} · ${t.preferences.cache.files(0)}`)).toBeDefined();
    expect(cleared).toBe(1);
  });

  it("does nothing when the confirmation is cancelled", async () => {
    let cleared = 0;
    setup({
      clearCache: () => {
        cleared += 1;
        return cache("0", 0);
      },
    });
    await openTab(t.preferences.tabs.cache);
    fireEvent.click(await screen.findByRole("button", { name: t.preferences.cache.clear }));
    fireEvent.click(screen.getByRole("button", { name: t.preferences.cache.cancel }));
    expect(screen.getByRole("button", { name: t.preferences.cache.clear })).toBeDefined();
    expect(cleared).toBe(0);
  });

  it("changes the folder at once, keeping the stored values (not the draft)", async () => {
    vi.mocked(openDialog).mockResolvedValue("D:\\Cache");
    const sent = setup();
    fireEvent.change(await screen.findByLabelText(t.preferences.general.autosaveInterval), {
      target: { value: "300" },
    });
    await openTab(t.preferences.tabs.cache);
    fireEvent.click(await screen.findByRole("button", { name: t.preferences.cache.change }));

    await waitFor(() => expect(sent).toEqual([{ ...stored, cacheDir: "D:\\Cache" }]));
    expect(vi.mocked(openDialog)).toHaveBeenCalledWith(expect.objectContaining({ directory: true }));
    await waitFor(() => expect(usePreferencesStore.getState().preferences?.cacheDir).toBe("D:\\Cache"));
    expect(screen.getByRole("button", { name: t.preferences.cache.resetFolder })).toHaveProperty(
      "disabled",
      false,
    );
  });

  it("does nothing when the folder picker is cancelled", async () => {
    vi.mocked(openDialog).mockResolvedValue(null);
    const sent = setup();
    await openTab(t.preferences.tabs.cache);
    fireEvent.click(await screen.findByRole("button", { name: t.preferences.cache.change }));
    await waitFor(() => expect(vi.mocked(openDialog)).toHaveBeenCalled());
    expect(sent).toEqual([]);
  });

  it("shows a failed clear in the tab", async () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    setup({
      // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- an `IpcError`
      clearCache: () => Promise.reject({ kind: "io", message: "access denied" }),
    });
    await openTab(t.preferences.tabs.cache);
    fireEvent.click(await screen.findByRole("button", { name: t.preferences.cache.clear }));
    fireEvent.click(screen.getByRole("button", { name: t.preferences.cache.confirm }));
    expect(await screen.findByRole("alert")).toHaveProperty("textContent", t.errors.kinds.io);
  });
});

const mcpStatus = (enabled: boolean, listening: boolean): McpStatus_Serialize => ({
  enabled,
  listening,
  endpoint: listening ? "\\\\.\\pipe\\cutframe-mcp-1234" : null,
  error: null,
});

const clientConfigs: McpClientConfigs = {
  executablePath: "C:\\Program Files\\Cutframe\\cutframe.exe",
  claudeDesktopJson: '{ "mcpServers": { "cutframe": {} } }',
  claudeCodeCommand: 'claude mcp add cutframe -- "C:\\Program Files\\Cutframe\\cutframe.exe" --mcp',
  codexToml: "[mcp_servers.cutframe]",
  antigravityJson: '{ "mcpServers": { "cutframe": {} } }',
};

const aiClient = (client: AiClient, detected: boolean, connected = false): AiClientState => ({
  client,
  detected,
  connected,
  configPath: `C:\\Users\\me\\${client}`,
});
const aiClients = [aiClient("codex", true), aiClient("cursor", true, true), aiClient("grok", false)];

describe("AI connector tab", () => {
  it("connects an AI program with one click", async () => {
    const calls: string[] = [];
    setup({
      getMcpStatus: () => mcpStatus(false, false),
      getAiClients: () => aiClients,
      getMcpClientConfigs: () => clientConfigs,
      setMcpEnabled: ({ enabled }) => {
        calls.push(`enabled ${enabled}`);
        return mcpStatus(enabled, enabled);
      },
      connectAiClient: ({ client }) => {
        calls.push(client);
        return aiClient(client, true, true);
      },
    });
    await openTab(t.preferences.tabs.integrations);
    const { programs } = t.preferences.integrations;
    const button = await screen.findByTestId("preferences-mcp-connect-codex");
    await waitFor(() => expect(button).toHaveProperty("disabled", false));
    expect(screen.queryByTestId("preferences-mcp-connect-cursor")).toBeNull();
    expect(screen.getByTestId("preferences-mcp-program-grok").textContent).toContain(programs.notDetected);

    fireEvent.click(button);

    expect(await screen.findByText(programs.next.codex)).toBeDefined();
    expect(screen.queryByTestId("preferences-mcp-connect-codex")).toBeNull();
    expect(calls).toEqual(["enabled true", "codex"]);
  });

  it("names the settings file it could not change", async () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    setup({
      getMcpStatus: () => mcpStatus(true, true),
      getAiClients: () => aiClients,
      getMcpClientConfigs: () => clientConfigs,
      // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- an `IpcError`
      connectAiClient: () => Promise.reject({ kind: "invalidClientConfig", message: "line 1" }),
    });
    await openTab(t.preferences.tabs.integrations);
    const button = await screen.findByTestId("preferences-mcp-connect-grok");
    await waitFor(() => expect(button).toHaveProperty("disabled", false));
    fireEvent.click(button);

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain(t.errors.kinds.invalidClientConfig);
    expect(alert.textContent).toContain(aiClient("grok", false).configPath);
    expect(screen.getByTestId("preferences-mcp-connect-grok")).toBeDefined();
  });

  it("turns the bridge on and shows the client snippets", async () => {
    const toggled: boolean[] = [];
    setup({
      getMcpStatus: () => mcpStatus(false, false),
      getAiClients: () => aiClients,
      getMcpClientConfigs: () => clientConfigs,
      setMcpEnabled: ({ enabled }) => {
        toggled.push(enabled);
        return mcpStatus(enabled, enabled);
      },
    });
    await openTab(t.preferences.tabs.integrations);

    const toggle = await screen.findByTestId("preferences-mcp-toggle");
    expect(toggle).toHaveProperty("checked", false);
    expect(screen.getByText(t.preferences.integrations.disabled)).toBeDefined();
    // Both install paths are there: the Claude Desktop extension and the manual snippets below it.
    expect(screen.getByTestId("preferences-mcp-extension")).toBeDefined();
    // The snippets are copyable before the connector is on, so setup can happen in either order.
    expect(screen.getByText(clientConfigs.claudeCodeCommand)).toBeDefined();

    fireEvent.click(toggle);

    await waitFor(() => expect(toggled).toEqual([true]));
    expect(await screen.findByText(t.preferences.integrations.listening)).toBeDefined();
    expect(screen.getByText(clientConfigs.claudeCodeCommand)).toBeDefined();
    expect(screen.getByText(clientConfigs.executablePath)).toBeDefined();
  });

  it.each([true, false])(
    "installs the Claude Desktop extension in one click (opened: %s)",
    async (opened) => {
      const calls: string[] = [];
      const path = "C:\\Users\\me\\Downloads\\cutframe.mcpb";
      setup({
        getMcpStatus: () => mcpStatus(false, false),
        getAiClients: () => aiClients,
        getMcpClientConfigs: () => clientConfigs,
        setMcpEnabled: ({ enabled }) => {
          calls.push(`enabled ${enabled}`);
          return mcpStatus(enabled, enabled);
        },
        installClaudeExtension: () => {
          calls.push("install");
          return { path, opened };
        },
      });
      await openTab(t.preferences.tabs.integrations);
      const button = await screen.findByTestId("preferences-mcp-install");
      await waitFor(() => expect(button).toHaveProperty("disabled", false));
      fireEvent.click(button);

      const { extension } = t.preferences.integrations;
      expect(await screen.findByText(opened ? extension.opened : extension.notFound)).toBeDefined();
      // The way that always works stays on screen: another program may have taken the file.
      expect(screen.getByText(extension.manual(path))).toBeDefined();
      expect(calls).toEqual(["enabled true", "install"]);
    },
  );

  // Regression: the tall AI connector tab pushed the dialog past a small window, so its title,
  // tabs, close button, Cancel and Save were all off screen and the modal looked like a hang.
  // jsdom has no layout, so this pins the structure that keeps them on screen.
  it("scrolls the tab body and keeps the buttons outside it", async () => {
    setup({
      getMcpStatus: () => mcpStatus(false, false),
      getAiClients: () => aiClients,
      getMcpClientConfigs: () => clientConfigs,
    });
    await openTab(t.preferences.tabs.integrations);
    await screen.findByTestId("preferences-mcp-toggle");

    const dialog = screen.getByTestId("preferences-dialog");
    expect(dialog.className).toContain("max-h-[calc(100dvh-2rem)]");
    expect(dialog.className).toContain("overflow-hidden");

    const body = screen.getByTestId("preferences-tab-body");
    expect(body.className).toContain("overflow-y-auto");
    expect(body.contains(screen.getByTestId("preferences-mcp-toggle"))).toBe(true);
    for (const id of ["preferences-save", "preferences-cancel"]) {
      expect(body.contains(screen.getByTestId(id))).toBe(false);
    }
    expect(body.contains(screen.getByRole("tablist"))).toBe(false);
  });

  it("words a failed start and leaves the connector off", async () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    setup({
      getMcpStatus: () => mcpStatus(false, false),
      getAiClients: () => aiClients,
      getMcpClientConfigs: () => clientConfigs,
      // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- an `IpcError`
      setMcpEnabled: () => Promise.reject({ kind: "unavailable", message: "pipe in use" }),
    });
    await openTab(t.preferences.tabs.integrations);
    fireEvent.click(await screen.findByTestId("preferences-mcp-toggle"));

    expect(await screen.findByRole("alert")).toBeDefined();
    expect(screen.getByTestId("preferences-mcp-toggle")).toHaveProperty("checked", false);
  });
});
