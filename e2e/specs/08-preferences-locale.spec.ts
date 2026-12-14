/**
 * Scenario 8 (design `e2e-testing.md` §5): switch to the Polish locale and back; a restart keeps
 * the choice. The language applies after a restart, so after each change the app quits with
 * File → Exit and starts again with the same data folder. The run's data folder is thrown away
 * afterwards, so the user's own preference is never touched.
 */
import type { Page } from "@playwright/test";

import { expect, test } from "../src/fixtures.ts";
import { menu, newProject, quitApp } from "../src/ui.ts";

const lang = (page: Page) => page.evaluate(() => document.documentElement.lang);

async function setLanguage(page: Page, language: "system" | "en" | "pl"): Promise<void> {
  await newProject(page);
  await menu(page, "edit", "preferences");
  await expect(page.getByTestId("preferences-dialog")).toBeVisible();
  await page.getByTestId("preferences-language").selectOption(language);
  await page.getByTestId("preferences-save").click();
  await expect(page.getByTestId("preferences-dialog")).toBeHidden();
}

test("the UI language survives a restart", async ({ app }) => {
  test.setTimeout(180_000);
  let page = app.page;

  await setLanguage(page, "pl");
  page = await app.restart(quitApp);
  await expect(page.getByTestId("home-screen")).toBeVisible();
  expect(await lang(page)).toBe("pl");
  await expect(page.getByTestId("home-new-project")).toHaveText("Nowy projekt");

  await setLanguage(page, "en");
  page = await app.restart(quitApp);
  await expect(page.getByTestId("home-screen")).toBeVisible();
  expect(await lang(page)).toBe("en");
  await expect(page.getByTestId("home-new-project")).toHaveText("New project");

  // Leave the app as it started for later specs.
  await setLanguage(page, "system");
  page = await app.restart(quitApp);
  await expect(page.getByTestId("home-screen")).toBeVisible();
});

// Regression: the AI connector tab is taller than the window, and it used to push the whole dialog
// off screen (title, tabs, close button, Cancel, Save), so the open modal looked like a hang.
test("the AI connector tab keeps the dialog's buttons on screen", async ({ app }) => {
  const page = app.page;
  await newProject(page);
  await menu(page, "edit", "preferences");
  const dialog = page.getByTestId("preferences-dialog");
  await expect(dialog).toBeVisible();
  await dialog.getByRole("tab").nth(3).dispatchEvent("mousedown");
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
  await dialog.getByRole("tab").nth(3).dispatchEvent("mousedown");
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
