/**
 * Scenario 8 (design `e2e-testing.md` §5): switch to the Polish locale and back; a restart keeps
 * the choice. The language applies after a restart, so after each change the app quits with
 * File → Exit and starts again with the same data folder. The run's data folder is thrown away
 * afterwards, so the user's own preference is never touched.
 */
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import type { Page } from "@playwright/test";

import { readAppState } from "../src/app.ts";
import { expect, test } from "../src/fixtures.ts";
import { McpClient } from "../src/mcp.ts";
import { appendToTimeline, copyFixture, goHome, importMedia, menu, newProject, quitApp } from "../src/ui.ts";

const lang = (page: Page) => page.evaluate(() => document.documentElement.lang);

async function setLanguage(page: Page, language: "system" | "en" | "pl"): Promise<void> {
  await newProject(page);
  await menu(page, "edit", "preferences");
  await expect(page.getByTestId("preferences-dialog")).toBeVisible();
  await page.getByTestId("preferences-language").selectOption(language);
  await page.getByTestId("preferences-save").click();
  await expect(page.getByTestId("preferences-dialog")).toBeHidden();
}

/** AI → Connect Claude, ChatGPT, Gemini, Grok… shows the connector tab, with every tab label inside the tab bar. */
async function checkConnectorTab(page: Page): Promise<void> {
  await newProject(page);
  await menu(page, "ai", "connect-ai-programs");
  const dialog = page.getByTestId("preferences-dialog");
  await expect(page.getByTestId("preferences-mcp-install")).toBeVisible();
  const outside = await dialog.getByRole("tablist").evaluate((list) => {
    const bar = list.getBoundingClientRect();
    return [...list.querySelectorAll("[role=tab]")]
      .filter((tab) => {
        const box = tab.getBoundingClientRect();
        return box.left < bar.left || box.right > bar.right || tab.scrollWidth > tab.clientWidth + 1;
      })
      .map((tab) => tab.textContent);
  });
  expect(outside).toEqual([]);
  await test.info().attach("connector-tab", { body: await page.screenshot(), contentType: "image/png" });
  await page.getByTestId("preferences-cancel").click();
  await expect(dialog).toBeHidden();
}

test("the UI language survives a restart", async ({ app }) => {
  test.setTimeout(180_000);
  let page = app.page;

  await setLanguage(page, "pl");
  page = await app.restart(quitApp);
  await expect(page.getByTestId("home-screen")).toBeVisible();
  expect(await lang(page)).toBe("pl");
  await expect(page.getByTestId("home-new-project")).toHaveText("Nowy projekt");
  await checkConnectorTab(page);

  await setLanguage(page, "en");
  page = await app.restart(quitApp);
  await expect(page.getByTestId("home-screen")).toBeVisible();
  expect(await lang(page)).toBe("en");
  await expect(page.getByTestId("home-new-project")).toHaveText("New project");
  await checkConnectorTab(page);

  // Leave the app as it started for later specs.
  await setLanguage(page, "system");
  page = await app.restart(quitApp);
  await expect(page.getByTestId("home-screen")).toBeVisible();
});

test("the classic theme applies at once and survives a restart", async ({ app }) => {
  test.setTimeout(180_000);
  let page = app.page;
  const shot = async (name: string) =>
    test.info().attach(name, { body: await page.screenshot(), contentType: "image/png" });
  const theme = () => page.evaluate(() => document.documentElement.dataset.theme);
  const pick = async (value: "kosmos" | "classic") => {
    await menu(page, "edit", "preferences");
    await page.getByTestId("preferences-theme").selectOption(value);
    expect(await theme()).toBe(value);
    await shot(`preferences-${value}`);
    await page.getByTestId("preferences-cancel").click();
    await expect(page.getByTestId("preferences-dialog")).toBeHidden();
  };

  await newProject(page);
  const film = copyFixture("h264-aac.mp4");
  await importMedia(page, [film]);
  await appendToTimeline(page, film);
  await shot("editor-kosmos");
  await pick("classic");
  await shot("editor-classic");

  await goHome(page);
  page = await app.restart(quitApp);
  await expect(page.getByTestId("home-screen")).toBeVisible();
  expect(await theme()).toBe("classic");
  await shot("home-classic");

  // Leave the app as it started for later specs.
  await newProject(page);
  await pick("kosmos");
});

// Regression: the AI connector tab is taller than the window, and it used to push the whole dialog
// off screen (title, tabs, close button, Cancel, Save), so the open modal looked like a hang.
test("the AI connector tab keeps the dialog's buttons on screen", async ({ app }) => {
  const page = app.page;
  await newProject(page);
  await menu(page, "edit", "preferences");
  const dialog = page.getByTestId("preferences-dialog");
  await expect(dialog).toBeVisible();
  await dialog.getByRole("tab").nth(4).dispatchEvent("mousedown");
  await expect(page.getByTestId("preferences-mcp-toggle")).toBeVisible();

  await expect(dialog.getByRole("tablist")).toBeInViewport({ ratio: 1 });
  await expect(page.getByTestId("preferences-save")).toBeInViewport({ ratio: 1 });
  await page.getByTestId("preferences-cancel").click();
  await expect(dialog).toBeHidden();
});

async function openConnectorTab(page: Page) {
  await newProject(page);
  await menu(page, "edit", "preferences");
  const dialog = page.getByTestId("preferences-dialog");
  await expect(dialog).toBeVisible();
  await dialog.getByRole("tab").nth(4).dispatchEvent("mousedown");
  const toggle = page.getByTestId("preferences-mcp-toggle");
  await expect(toggle).toBeEnabled();
  return { dialog, toggle };
}

// Regression: turning the connector on created its named pipe outside the Tokio runtime, which
// crashed the app, and because `mcp.json` then said enabled, every later start crashed too.
test("the AI connector turns on and the app still starts with it on", async ({ app }) => {
  test.setTimeout(180_000);
  let page = app.page;

  let { dialog, toggle } = await openConnectorTab(page);
  await toggle.click();
  await expect(toggle).toBeChecked();
  await expect(dialog).toContainText(/\\\\\.\\pipe\\cutframe-mcp-\d+/);
  await page.getByTestId("preferences-cancel").click();
  await expect(dialog).toBeHidden();

  page = await app.restart(quitApp);
  await expect(page.getByTestId("home-screen")).toBeVisible();
  ({ dialog, toggle } = await openConnectorTab(page));
  await expect(toggle).toBeChecked();
  await expect(dialog).toContainText(/\\\\\.\\pipe\\cutframe-mcp-\d+/);

  // Leave the connector off for later specs.
  await toggle.click();
  await expect(toggle).not.toBeChecked();
  await page.getByTestId("preferences-cancel").click();
  await expect(dialog).toBeHidden();
});

// The Edit menu once had 55 entries and ran far below a small window.
test("every main menu fits the window without scrolling", async ({ page }) => {
  await newProject(page);
  for (const name of ["edit", "clip", "insert", "ai"]) {
    await page.getByTestId(`menu-${name}`).click();
    const open = page.locator("[role=menu]");
    await expect(open).toBeVisible();
    await test.info().attach(`menu-${name}`, { body: await page.screenshot(), contentType: "image/png" });
    expect(await open.evaluate((el) => el.scrollHeight - el.clientHeight), name).toBeLessThanOrEqual(1);
    await page.keyboard.press("Escape");
    await expect(open).toHaveCount(0);
  }
});

test("one click adds Cutframe to an AI program's own settings", async ({ app }) => {
  const page = app.page;
  // The e2e build keeps the programs' settings in its data folder, never in the real home folder.
  const { dataDir } = readAppState()!;
  const home = join(dataDir, "home");
  const settings = join(home, ".gemini", "config", "mcp_config.json");
  mkdirSync(dirname(settings), { recursive: true });
  writeFileSync(settings, '{ "mcpServers": { "mine": { "command": "x" } } }');

  const { dialog, toggle } = await openConnectorTab(page);
  for (const client of ["codex", "cursor", "antigravity", "geminiCli", "grok"]) {
    await page.getByTestId(`preferences-mcp-connect-${client}`).click();
    await expect(page.getByTestId(`preferences-mcp-connect-${client}`)).toBeHidden();
  }
  await expect(toggle).toBeChecked();
  await page.getByTestId("preferences-mcp-programs").scrollIntoViewIfNeeded();
  await test.info().attach("ai-programs", { body: await page.screenshot(), contentType: "image/png" });

  const { mcpServers } = JSON.parse(readFileSync(settings, "utf8")) as {
    mcpServers: Record<string, { command: string; args?: string[] }>;
  };
  expect(mcpServers.mine).toEqual({ command: "x" });
  const server = mcpServers.cutframe!;
  expect(server.args).toEqual(["--mcp"]);
  expect(readFileSync(join(home, ".codex", "config.toml"), "utf8")).toContain("[mcp_servers.cutframe]");
  // What was written starts a server that reaches this app.
  const mcp = new McpClient(dataDir, [server.command, ...server.args!]);
  try {
    expect((await mcp.listTools()).length).toBeGreaterThan(50);
    await mcp.call("get_project_summary");
  } finally {
    mcp.close();
  }

  // Leave the connector off for later specs.
  await toggle.click();
  await expect(toggle).not.toBeChecked();
  await page.getByTestId("preferences-cancel").click();
  await expect(dialog).toBeHidden();
});
