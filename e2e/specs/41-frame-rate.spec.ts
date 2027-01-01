/**
 * A project follows the frame rate of its first footage, and says so when later footage has another
 * one (task 1003, design `project-lifecycle.md` §12): one undo step, a notice once per rate, and a
 * line in *Project settings* and the export dialog.
 */
import type { Locator, Page } from "@playwright/test";

import type { ProjectSnapshot } from "../src/api.ts";
import { expect, test } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import {
  allClips,
  appendToTimeline,
  importMedia,
  menu,
  newProject,
  snapshot,
  waitForSnapshot,
} from "../src/ui.ts";

const FPS_25 = fixture("h264-444-slices.mp4");
const FPS_30 = fixture("h264-aac.mp4");
const PHOTO = fixture("image.png");

const rateOf = (s: ProjectSnapshot) =>
  `${s.project.settings.frameRate.num}/${s.project.settings.frameRate.den}`;
const times = (s: ProjectSnapshot) => allClips(s).map(({ id, start, duration }) => ({ id, start, duration }));
const notice = (page: Page) => page.getByTestId("frame-rate-use");

/** A new project, without a notice that an earlier spec left on the screen. */
async function freshProject(page: Page): Promise<void> {
  await newProject(page);
  const keep = page.getByTestId("frame-rate-keep");
  while ((await keep.count()) > 0) await keep.first().click();
}

async function undo(page: Page): Promise<ProjectSnapshot> {
  const { revision } = await snapshot(page);
  await menu(page, "edit", "undo");
  return waitForSnapshot(page, (s) => s.revision > revision, "undone");
}

/** The native preview covers anything of the page under it, so a toast there could not be seen. */
async function expectBesidePreview(page: Page, toast: Locator): Promise<void> {
  const box = (await toast.boundingBox())!;
  const preview = (await page.getByTestId("preview-area").boundingBox())!;
  const apart =
    box.y >= preview.y + preview.height ||
    box.x >= preview.x + preview.width ||
    box.x + box.width <= preview.x ||
    box.y + box.height <= preview.y;
  expect(apart, JSON.stringify({ box, preview })).toBe(true);
}

test("a new project takes the rate of its first video, undone with the clip", async ({ page }) => {
  await freshProject(page);
  const imported = await importMedia(page, [FPS_25]);
  expect(rateOf(imported)).toBe("30/1");

  const added = await appendToTimeline(page, FPS_25);
  expect(rateOf(added)).toBe("25/1");
  expect(added.history.current).toBe(imported.history.current + 1);
  const toast = page.getByRole("status").filter({ hasText: "25 fps" });
  await expect(toast).toBeVisible();
  await expectBesidePreview(page, toast);
  await expect(notice(page)).toHaveCount(0);

  const undone = await undo(page);
  expect(allClips(undone)).toHaveLength(0);
  expect(rateOf(undone)).toBe("30/1");
});

test("footage of another rate later: Use 25 fps moves no clip, and it asks once", async ({ page }, info) => {
  await freshProject(page);
  await importMedia(page, [PHOTO, FPS_25]);
  await appendToTimeline(page, PHOTO);
  const added = await appendToTimeline(page, FPS_25);
  expect(rateOf(added)).toBe("30/1");

  await expect(notice(page)).toBeVisible();
  await expectBesidePreview(page, page.getByRole("status").filter({ has: notice(page) }));
  await info.attach("notice", { body: await page.screenshot(), contentType: "image/png" });
  await notice(page).click();
  const used = await waitForSnapshot(page, (s) => rateOf(s) === "25/1", "the project is 25 fps");
  expect(times(used)).toEqual(times(added));
  expect(used.history.current).toBe(added.history.current + 1);
  await expect(notice(page)).toHaveCount(0);

  const undone = await undo(page);
  expect(rateOf(undone)).toBe("30/1");
  expect(times(undone)).toEqual(times(added));
  await appendToTimeline(page, FPS_25);
  // A notice would follow the edit at once; give it time to be wrong.
  await page.waitForTimeout(1000);
  await expect(notice(page)).toHaveCount(0);
});

test("footage that suits changes nothing, and Keep 30 fps keeps the rate", async ({ page }) => {
  await freshProject(page);
  await importMedia(page, [FPS_30, FPS_25]);
  expect(rateOf(await appendToTimeline(page, FPS_30))).toBe("30/1");
  await page.waitForTimeout(500);
  await expect(notice(page)).toHaveCount(0);

  const added = await appendToTimeline(page, FPS_25);
  await page.getByTestId("frame-rate-keep").click();
  await expect(notice(page)).toHaveCount(0);
  const kept = await snapshot(page);
  expect(rateOf(kept)).toBe("30/1");
  expect(kept.history.current).toBe(added.history.current);
});

test("Project settings and the export dialog name the rate most of the footage has", async ({ page }) => {
  await freshProject(page);
  await importMedia(page, [PHOTO, FPS_25]);
  await appendToTimeline(page, PHOTO);
  const added = await appendToTimeline(page, FPS_25);
  expect(added.project.frameRateMismatch).toEqual({ num: 25, den: 1 });
  await page.getByTestId("frame-rate-keep").click();

  await page.getByTestId("action-export").click();
  await page.getByTestId("export-target-video").click();
  const issue = page.locator('[data-testid="export-issue"][data-issue^="frameRateDiffers"]');
  await expect(issue).toContainText("25 fps");
  await expect(page.getByTestId("export-start")).toBeEnabled();
  // Judged against the rate of this export.
  if (!(await page.getByTestId("export-frame-rate").isVisible()))
    await page.getByTestId("export-custom-toggle").click();
  await page.getByTestId("export-frame-rate").selectOption({ label: "25 fps" });
  await expect(issue).toHaveCount(0);
  await page.getByTestId("export-cancel").click();
  await expect(page.locator("[data-slot=dialog-overlay], [data-slot=dialog-content]")).toHaveCount(0);

  await menu(page, "file", "project-settings");
  const note = page.getByTestId("project-settings-rate-note");
  await expect(note).toContainText("25 fps");
  await page.getByTestId("project-settings-use-rate").click();
  await expect(page.getByTestId("project-settings-rate")).toHaveValue("25/1");
  await expect(note).toHaveCount(0);
  await page.getByTestId("project-settings-apply").click();
  const applied = await waitForSnapshot(page, (s) => rateOf(s) === "25/1", "the project is 25 fps");
  expect(applied.project.frameRateMismatch).toBeNull();
});
