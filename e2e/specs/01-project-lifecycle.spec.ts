/**
 * Scenario 1 (design `e2e-testing.md` §5): launch, home screen, new project, save, reopen from
 * the recent list.
 */
import { join } from "node:path";

import { expect, test, workDir } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import {
  allClips,
  appendToTimeline,
  goHome,
  importMedia,
  menu,
  newProject,
  queueDialogs,
  snapshot,
  waitForSnapshot,
} from "../src/ui.ts";

test("the app starts on the home screen", async ({ page }) => {
  await goHome(page);
  await expect(page.getByTestId("home-new-project")).toBeVisible();
  await expect(page.getByTestId("home-open-project")).toBeVisible();
});

test("a new project is saved and reopened from the recent list", async ({ page }) => {
  await newProject(page);
  const clip = fixture("h264-aac.mp4");
  await importMedia(page, [clip]);
  await appendToTimeline(page, clip);
  expect((await snapshot(page)).dirty).toBe(true);

  const file = join(workDir(), "lifecycle.cutframe");
  await queueDialogs(page, { kind: "save", value: file });
  await menu(page, "file", "save");
  const saved = await waitForSnapshot(
    page,
    (s) => s.filePath === file && !s.dirty,
    "saved to the work folder",
  );
  const clips = allClips(saved).length;

  await goHome(page);
  const card = page.locator(`[data-testid="recent-project"][data-path="${file.replaceAll("\\", "\\\\")}"]`);
  await expect(card).toBeVisible();
  await card.click();
  await expect(page.getByTestId("editor")).toBeVisible();

  const reopened = await waitForSnapshot(page, (s) => s.filePath === file, "the saved project open again");
  expect(reopened.dirty).toBe(false);
  expect(reopened.project.id).toBe(saved.project.id);
  expect(allClips(reopened)).toHaveLength(clips);
  expect(reopened.project.media.map((m) => m.path)).toEqual([clip]);
});
