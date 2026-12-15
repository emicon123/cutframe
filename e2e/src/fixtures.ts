/**
 * The Playwright `test` for Cutframe specs: attaches each worker to the app the global setup
 * started (over CDP), gives specs that page as `page`, and takes a screenshot of the webview after
 * every test into `results/screenshots/` (the native preview window is not part of the webview, so
 * it shows as an empty area there; `preview.ts` reads the preview content back instead).
 */
import { mkdirSync } from "node:fs";
import { join } from "node:path";

import { test as base, type Browser, expect, type Page } from "@playwright/test";

import { readAppState, startApp, stopApp, waitForCdpClosed, waitForExit, writeAppState } from "./app.ts";
import { connect } from "./connect.ts";
import { RESULTS_DIR } from "./paths.ts";

export type App = {
  page: Page;
  /**
   * Quits the app (whole process tree) and starts it again with the same data folder, as a user
   * restarting it would; returns the new page. Preferences and the recent list survive.
   * `quit` closes the app the way a user does (WebView2 writes its storage, e.g. localStorage,
   * only on a clean exit); without it, or if the app is still running 15 s later, the process tree
   * is killed.
   */
  restart(quit?: (page: Page) => Promise<void>): Promise<Page>;
};

/** The work folder of this run (projects, exports, copies of fixtures), inside the temp root. */
export function workDir(): string {
  const dir = process.env.CUTFRAME_E2E_WORK;
  if (!dir) throw new Error("CUTFRAME_E2E_WORK is not set: run the specs through `pnpm e2e`");
  return dir;
}

const safeName = (title: string) =>
  title
    .replace(/[^\w.-]+/g, "-")
    .replace(/^-|-$/g, "")
    .slice(0, 120);

export const test = base.extend<{ page: Page }, { app: App }>({
  app: [
    async ({}, use) => {
      let connection: { browser: Browser; page: Page } | null = null;
      const current = () => {
        const state = readAppState();
        if (!state) throw new Error("no running app: run the specs through `pnpm e2e`");
        return state;
      };
      /** Kills the running app and starts it again with the same data folder and port. */
      const relaunch = async () => {
        const state = current();
        stopApp(state.pid);
        await waitForExit(state.pid);
        await waitForCdpClosed(state.port);
        const next = await startApp({ dataDir: state.dataDir, port: state.port });
        writeAppState(next);
        return connect(next.port);
      };
      try {
        connection = await connect(current().port);
      } catch (error) {
        // A worker that starts after a failed test (Playwright replaces the worker) cannot always
        // attach to the WebView2 the previous worker used ("Browser context management is not
        // supported"): restart the app, so one failure does not fail every spec after it.
        console.warn(`[e2e] cannot attach to the running app, restarting it: ${String(error)}`);
        connection = await relaunch();
      }
      const app: App = {
        get page() {
          if (!connection) throw new Error("the app is restarting");
          return connection.page;
        },
        async restart(quit) {
          const state = current();
          if (quit && connection) {
            await quit(connection.page);
            await waitForExit(state.pid);
          }
          await connection?.browser.close();
          connection = null;
          connection = await relaunch();
          return connection.page;
        },
      };
      await use(app);
      await connection?.browser.close();
    },
    { scope: "worker" },
  ],

  page: async ({ app }, use, testInfo) => {
    await use(app.page);
    const dir = join(RESULTS_DIR, "screenshots");
    mkdirSync(dir, { recursive: true });
    const path = join(dir, `${safeName(testInfo.titlePath.slice(1).join(" "))}.png`);
    try {
      await app.page.screenshot({ path });
      await testInfo.attach("webview", { path, contentType: "image/png" });
    } catch {
      // The page went away (a failed restart); the failure itself is reported already.
    }
  },
});

export { expect };
