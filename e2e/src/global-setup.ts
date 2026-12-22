/**
 * Playwright global setup: starts the e2e build once for the whole run, with the CDP port on
 * 127.0.0.1 and a fresh temporary `CUTFRAME_DATA_DIR`, and checks that Playwright can attach to
 * it. The returned teardown stops the app's whole process tree (also when specs failed), copies the
 * app logs into `results/app-logs/` and deletes the temporary folder.
 *
 * Workers attach to the same app through `fixtures.ts`; the app's pid is kept in
 * `results/app.json` so a spec that restarts the app (preferences) and the teardown agree on it.
 */
import { cpSync, existsSync, mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import {
  clearAppState,
  DEFAULT_CDP_PORT,
  logsDir,
  readAppState,
  removeDir,
  seedPreferences,
  startApp,
  stopApp,
  waitForExit,
  writeAppState,
} from "./app.ts";
import { connect } from "./connect.ts";
import { RESULTS_DIR } from "./paths.ts";

/**
 * Proxies and background rendering start off, so automatic work never changes the timing of a spec.
 * A spec about them turns on what it needs and turns it off again.
 */
const AUTOMATIC_OPTIONS_OFF = {
  schemaVersion: 6,
  useProxies: false,
  autoProxies: false,
  autoRenderCache: false,
};

export default async function globalSetup(): Promise<() => Promise<void>> {
  // A run that was killed before its teardown may have left its app behind.
  const stale = readAppState();
  if (stale) {
    stopApp(stale.pid);
    await waitForExit(stale.pid);
    clearAppState();
  }

  const root = mkdtempSync(join(tmpdir(), "cutframe-e2e-"));
  const dataDir = join(root, "data");
  const workDir = join(root, "work");
  mkdirSync(workDir, { recursive: true });
  // Workers start after the global setup and inherit these.
  process.env.CUTFRAME_E2E_ROOT = root;
  process.env.CUTFRAME_E2E_DATA = dataDir;
  process.env.CUTFRAME_E2E_WORK = workDir;
  process.env.CUTFRAME_E2E_PORT = String(DEFAULT_CDP_PORT);

  const teardown = async () => {
    const state = readAppState();
    if (state) {
      stopApp(state.pid);
      await waitForExit(state.pid);
    }
    clearAppState();
    const logs = logsDir(dataDir);
    if (existsSync(logs)) {
      const target = join(RESULTS_DIR, "app-logs");
      rmSync(target, { recursive: true, force: true });
      cpSync(logs, target, { recursive: true });
    }
    await removeDir(root);
  };

  try {
    seedPreferences(dataDir, AUTOMATIC_OPTIONS_OFF);
    const state = await startApp({ dataDir, port: DEFAULT_CDP_PORT });
    writeAppState(state);
    const { browser } = await connect(state.port);
    await browser.close();
  } catch (error) {
    await teardown();
    throw error;
  }
  return teardown;
}
