/**
 * Connects Playwright to the app's WebView2 over CDP and finds the Cutframe page.
 *
 * `connectOverCDP` attaches to the existing browser: specs use its default context and the one
 * page the app shows; they never create contexts or pages (design `e2e-testing.md` §7).
 * `browser.close()` only disconnects; the app keeps running.
 */
import { type Browser, chromium, type Page } from "@playwright/test";

import { cdpEndpoint } from "./app.ts";

/** The app page: Tauri serves the embedded UI from `http://tauri.localhost` on Windows. */
const isAppPage = (page: Page): boolean => /^(http|https|tauri):\/\/tauri\.localhost/.test(page.url());

export async function connect(port: number, timeoutMs = 30_000): Promise<{ browser: Browser; page: Page }> {
  const browser = await chromium.connectOverCDP(cdpEndpoint(port));
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    const page = browser
      .contexts()
      .flatMap((context) => context.pages())
      .find(isAppPage);
    if (page) {
      await page.waitForFunction(() => window.__cutframeE2E !== undefined, null, {
        timeout: Math.max(1000, deadline - Date.now()),
      });
      return { browser, page };
    }
    if (Date.now() > deadline) {
      const urls = browser.contexts().flatMap((c) => c.pages().map((p) => p.url()));
      await browser.close();
      throw new Error(`no Cutframe page over CDP (pages: ${urls.join(", ") || "none"})`);
    }
    await new Promise((resolve) => setTimeout(resolve, 200));
  }
}
