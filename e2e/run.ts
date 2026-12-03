/**
 * Entry point of the root scripts (run by Node directly; type stripping, no build step):
 *
 *   pnpm e2e [--no-build] [-- <playwright args>]   build the e2e app, run every spec
 *   pnpm e2e:app [--no-build] [--port=<n>]           build it, start it with the CDP port and keep it
 *                                                    running for Playwright MCP until Ctrl+C, the
 *                                                    app window is closed or `pnpm e2e:app --stop`
 *   pnpm e2e:app --stop                              stop the app a running `pnpm e2e:app` started
 *
 * The e2e build is the debug profile (`profile.dev`: opt-level 3 for dependencies, so decoding and
 * rendering stay fast) with `--features e2e`, and the UI built with `VITE_E2E=1`. Both go to
 * `target/e2e/` (own `CARGO_TARGET_DIR`, own Vite `outDir`), so `pnpm dev`, `pnpm build`,
 * `ui/dist/` and `target/debug/` are never replaced by a test build. See docs/testing-e2e.md.
 */
import { spawn, type SpawnOptions } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import {
  cdpEndpoint,
  clearAppState,
  DEFAULT_CDP_PORT,
  isRunning,
  readAppState,
  startApp,
  stopApp,
  waitForExit,
  writeAppState,
} from "./src/app.ts";
import { APP_EXE, E2E_DIR, INTERACTIVE_STATE_FILE, ROOT, TARGET_DIR, UI_DIST } from "./src/paths.ts";

const args = process.argv.slice(2);
const mode = args[0] === "app" ? "app" : "test";
const rest = mode === "app" ? args.slice(1) : args;
const noBuild = rest.includes("--no-build");
const portArg = rest.find((a) => a.startsWith("--port="));
const port = portArg ? Number(portArg.slice("--port=".length)) : DEFAULT_CDP_PORT;
const separator = rest.indexOf("--");
const playwrightArgs = separator >= 0 ? rest.slice(separator + 1) : rest.filter((a) => a !== "--no-build");

/** pnpm without a shell: the pnpm that runs this script (npm_execpath), else the PATH shim. */
const PNPM_JS = process.env.npm_execpath;
const pnpm = (a: string[]): [string, string[]] => {
  if (PNPM_JS && /\.[cm]?js$/.test(PNPM_JS)) return [process.execPath, [PNPM_JS, ...a]];
  if (PNPM_JS && /\.exe$/i.test(PNPM_JS)) return [PNPM_JS, a];
  return [process.platform === "win32" ? "pnpm.cmd" : "pnpm", a];
};

function run(command: string, commandArgs: string[], options: SpawnOptions = {}): Promise<number> {
  return new Promise((resolve, reject) => {
    const child = spawn(command, commandArgs, {
      cwd: ROOT,
      stdio: "inherit",
      // Only the pnpm .cmd shim fallback needs a shell on Windows.
      shell: command.endsWith(".cmd"),
      ...options,
    });
    child.on("error", reject);
    child.on("exit", (code) => resolve(code ?? 1));
  });
}

async function step(title: string, [command, commandArgs]: [string, string[]], env: NodeJS.ProcessEnv = {}) {
  console.log(`\n[e2e] ${title}`);
  const code = await run(command, commandArgs, { env: { ...process.env, ...env } });
  if (code !== 0) {
    console.error(`[e2e] ${title} failed (exit ${code})`);
    process.exit(code);
  }
}

/** FFmpeg for the Rust build: the provisioned `.ffmpeg/` unless the shell already points elsewhere. */
function ffmpegEnv(): NodeJS.ProcessEnv {
  const dir = process.env.FFMPEG_DIR ?? join(ROOT, ".ffmpeg");
  return {
    FFMPEG_DIR: dir,
    FFMPEG_INCLUDE_DIR: process.env.FFMPEG_INCLUDE_DIR ?? join(dir, "include"),
    FFMPEG_LIBS_DIR: process.env.FFMPEG_LIBS_DIR ?? join(dir, "lib"),
  };
}

async function build() {
  // ui/src/generated/licenses.json is imported by the About dialog and git-ignored.
  await step("licence notices", [process.execPath, ["scripts/gen-licenses.mjs"]]);
  await step(
    `UI with VITE_E2E=1 -> ${UI_DIST}`,
    pnpm(["--dir", "ui", "exec", "vite", "build", "--outDir", UI_DIST, "--emptyOutDir"]),
    { VITE_E2E: "1" },
  );
  await step(
    `app (debug, --features e2e) -> ${APP_EXE}`,
    pnpm([
      "tauri",
      "build",
      "--debug",
      "--no-bundle",
      "--features",
      "e2e",
      "--config",
      join("e2e", "tauri.e2e.conf.json"),
    ]),
    { ...ffmpegEnv(), CARGO_TARGET_DIR: TARGET_DIR },
  );
}

async function runSuite() {
  console.log("\n[e2e] specs (results in e2e/results/)");
  const code = await run(...pnpm(["exec", "playwright", "test", ...playwrightArgs]), { cwd: E2E_DIR });
  // Safety net: the global teardown stops the app, but not if Playwright itself was killed.
  const left = readAppState();
  if (left && isRunning(left.pid)) {
    stopApp(left.pid);
    await waitForExit(left.pid);
  }
  process.exit(code);
}

/** Stops the app of an earlier `pnpm e2e:app` (e.g. one an agent left running in the background). */
async function stopInteractive(): Promise<boolean> {
  const state = readAppState(INTERACTIVE_STATE_FILE);
  clearAppState(INTERACTIVE_STATE_FILE);
  if (!state || !isRunning(state.pid)) return false;
  stopApp(state.pid);
  await waitForExit(state.pid);
  console.log(`[e2e] stopped the e2e app (pid ${state.pid}); its data folder stays at ${state.dataDir}`);
  return true;
}

async function runApp() {
  await stopInteractive();
  const dataDir = mkdtempSync(join(tmpdir(), "cutframe-e2e-app-"));
  const state = await startApp({ dataDir, port });
  writeAppState(state, INTERACTIVE_STATE_FILE);
  console.log(`
[e2e] Cutframe (e2e build) is running, pid ${state.pid}
      CDP endpoint:      ${cdpEndpoint(state.port)}
      CUTFRAME_DATA_DIR: ${dataDir}
      Playwright MCP:    claude mcp add playwright -- npx @playwright/mcp@0.0.86 --cdp-endpoint ${cdpEndpoint(state.port)}
      Stop: Ctrl+C here, close the app window, or "pnpm e2e:app --stop" from another shell.`);
  const stop = async () => {
    stopApp(state.pid);
    await waitForExit(state.pid);
    clearAppState(INTERACTIVE_STATE_FILE);
    process.exit(0);
  };
  process.on("SIGINT", () => void stop());
  process.on("SIGTERM", () => void stop());
  process.on("SIGBREAK", () => void stop());
  await waitForExit(state.pid, Number.POSITIVE_INFINITY);
  clearAppState(INTERACTIVE_STATE_FILE);
  console.log("[e2e] the app exited");
}

if (mode === "app" && rest.includes("--stop")) {
  if (!(await stopInteractive())) console.log("[e2e] no e2e app from `pnpm e2e:app` is running");
} else {
  if (!noBuild) await build();
  if (mode === "app") await runApp();
  else await runSuite();
}
