/**
 * Starts and stops the e2e build of Cutframe with the WebView2 DevTools protocol (CDP) on
 * 127.0.0.1, for the Playwright suite (`pnpm e2e`) and for Playwright MCP (`pnpm e2e:app`).
 *
 * The CDP port comes only from `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`, which only this module
 * sets: the app itself never opens a debugging port. `CUTFRAME_DATA_DIR` moves every app folder
 * (preferences, recent list, autosave, WebView2 profile, logs) into a throwaway folder; only the
 * e2e build (`--features e2e`) honours it.
 */
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { APP_EXE, APP_STATE_FILE, FFMPEG_BIN } from "./paths.ts";

export const CDP_HOST = "127.0.0.1";
/**
 * The CDP port: 9222, or `CUTFRAME_E2E_CDP_PORT` when set. Windows can reserve a range around
 * 9222 for Hyper-V/WSL (`netsh int ipv4 show excludedportrange protocol=tcp`); WebView2 then
 * silently opens no endpoint, and the run needs another port.
 */
export const DEFAULT_CDP_PORT = Number(process.env.CUTFRAME_E2E_CDP_PORT ?? "") || 9222;

export type AppState = {
  pid: number;
  port: number;
  /** `CUTFRAME_DATA_DIR` of the run. */
  dataDir: string;
};

export const cdpEndpoint = (port: number): string => `http://${CDP_HOST}:${port}`;

/** `GET /json/version` of the endpoint, or `null` while nothing answers there. */
async function cdpVersion(port: number): Promise<unknown> {
  try {
    const response = await fetch(`${cdpEndpoint(port)}/json/version`, { signal: AbortSignal.timeout(1000) });
    return response.ok ? await response.json() : null;
  } catch {
    return null;
  }
}

/** The file *Import subtitles* reads instead of asking, once a spec has written it. */
export const subtitlesFile = (dataDir: string): string => join(dataDir, "import-subtitles.ass");

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

export function isRunning(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

/**
 * Starts the e2e build and waits until its CDP endpoint answers. Fails when the binary is missing
 * (`pnpm e2e` builds it), when something already listens on the port (another `pnpm e2e:app`?)
 * or when the app exits or does not open the port within `timeoutMs`.
 */
export async function startApp(options: {
  dataDir: string;
  port?: number;
  timeoutMs?: number;
}): Promise<AppState> {
  const port = options.port ?? DEFAULT_CDP_PORT;
  if (!existsSync(APP_EXE)) {
    throw new Error(`${APP_EXE} is missing: build it with \`pnpm e2e\` (or \`pnpm e2e:app\`) first`);
  }
  if ((await cdpVersion(port)) !== null) {
    throw new Error(
      `something already answers on ${cdpEndpoint(port)} (a running \`pnpm e2e:app\`?); stop it first`,
    );
  }
  mkdirSync(options.dataDir, { recursive: true });

  const child = spawn(APP_EXE, [], {
    cwd: dirname(APP_EXE),
    env: {
      ...process.env,
      CUTFRAME_DATA_DIR: options.dataDir,
      // The voiceover recorder records a steady synthetic tone (input id "synthetic") instead of
      // the PC's microphones, so recording works on any machine and never picks up the room.
      CUTFRAME_E2E_SYNTHETIC_INPUT: "1",
      // Text to speech speaks a tone (voice "Test voice"), so it works without installed voices.
      CUTFRAME_E2E_FAKE_VOICE: "1",
      // Import subtitles reads this file while it exists, instead of opening its native dialog.
      CUTFRAME_E2E_SUBTITLES: subtitlesFile(options.dataDir),
      // Chromium binds --remote-debugging-port to 127.0.0.1 only.
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`,
      PATH: `${FFMPEG_BIN}${process.platform === "win32" ? ";" : ":"}${process.env.PATH ?? ""}`,
    },
    stdio: "ignore",
    detached: false,
    windowsHide: false,
  });
  const pid = child.pid;
  if (pid === undefined) throw new Error(`could not start ${APP_EXE}`);
  let exited: string | null = null;
  child.on("exit", (code, signal) => (exited = `exited with ${code ?? signal}`));
  child.on("error", (error) => (exited = error.message));
  child.unref();

  const deadline = Date.now() + (options.timeoutMs ?? 60_000);
  while (Date.now() < deadline) {
    if (exited !== null) throw new Error(`the app ${exited} before its CDP port opened`);
    if ((await cdpVersion(port)) !== null) return { pid, port, dataDir: options.dataDir };
    await sleep(250);
  }
  const report = startReport(options.dataDir);
  stopApp(pid);
  throw new Error(
    `no CDP endpoint on ${cdpEndpoint(port)} within ${options.timeoutMs ?? 60_000} ms\n${report}`,
  );
}

/**
 * What tells apart the reasons for a missing CDP endpoint, for runs nobody can look at (CI): the
 * WebView2 command lines (did the port reach them?), the port ranges Windows keeps for itself and
 * the end of the app log.
 */
function startReport(dataDir: string): string {
  const output = (command: string, args: string[]): string => {
    try {
      return execFileSync(command, args, { encoding: "utf8", timeout: 30_000 }).trim();
    } catch (error) {
      return String(error);
    }
  };
  const parts: string[] = [];
  if (process.platform === "win32") {
    const browsers =
      "Get-CimInstance Win32_Process -Filter \"Name='msedgewebview2.exe'\" | " +
      "Where-Object { $_.CommandLine -notmatch '--type=' } | ForEach-Object { $_.CommandLine }";
    parts.push(
      `WebView2 browser processes:\n${output("powershell", ["-NoProfile", "-Command", browsers]) || "none"}`,
      output("netsh", ["int", "ipv4", "show", "excludedportrange", "protocol=tcp"]),
    );
  }
  const logs = logsDir(dataDir);
  const lines = existsSync(logs)
    ? readdirSync(logs).flatMap((name) => readFileSync(join(logs, name), "utf8").trimEnd().split("\n"))
    : [];
  parts.push(`End of the app log:\n${lines.slice(-60).join("\n") || "empty"}`);
  return parts.join("\n\n");
}

/**
 * Stops the app and every process it started (WebView2), by pid. Only the process tree this
 * module started: never another Cutframe the user has open.
 */
export function stopApp(pid: number): void {
  if (!isRunning(pid)) return;
  if (process.platform === "win32") {
    try {
      execFileSync("taskkill", ["/PID", String(pid), "/T", "/F"], { stdio: "ignore" });
    } catch {
      // Already gone between the check and the kill.
    }
  } else {
    process.kill(pid, "SIGKILL");
  }
}

/** Waits until `pid` has exited (WebView2 releases its profile folder only then). */
export async function waitForExit(pid: number, timeoutMs = 15_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (isRunning(pid) && Date.now() < deadline) await sleep(100);
}

/**
 * Writes `preferences.json` into a data folder before the app's first start. Fields left out take
 * the app's defaults; the app migrates an older `schemaVersion` itself.
 */
export function seedPreferences(dataDir: string, preferences: Record<string, unknown>): void {
  // The config folder of `src-tauri/src/e2e.rs`.
  const dir = join(dataDir, "config");
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "preferences.json"), JSON.stringify(preferences, null, 2));
}

export function writeAppState(state: AppState, file = APP_STATE_FILE): void {
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, JSON.stringify(state, null, 2));
}

export function readAppState(file = APP_STATE_FILE): AppState | null {
  if (!existsSync(file)) return null;
  return JSON.parse(readFileSync(file, "utf8")) as AppState;
}

export function clearAppState(file = APP_STATE_FILE): void {
  rmSync(file, { force: true });
}

/** Removes a data folder; WebView2 may hold files for a moment after the app exits. */
export async function removeDir(dir: string): Promise<void> {
  for (let attempt = 0; attempt < 20; attempt++) {
    try {
      rmSync(dir, { recursive: true, force: true });
      return;
    } catch {
      await sleep(250);
    }
  }
}

export const logsDir = (dataDir: string): string => join(dataDir, "logs");

/** Waits until nothing answers on the CDP port (the WebView2 browser process has gone too). */
export async function waitForCdpClosed(port: number, timeoutMs = 15_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while ((await cdpVersion(port)) !== null) {
    if (Date.now() > deadline) throw new Error(`${cdpEndpoint(port)} still answers after the app exited`);
    await sleep(200);
  }
}
