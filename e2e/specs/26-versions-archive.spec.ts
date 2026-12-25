/**
 * Project versions and collecting files (F3.59, F3.60, design `versions-archive.md`): a named
 * version brings a deleted clip back in one undo step, and a collected project opens with its media
 * after the original files are gone.
 */
import { mkdirSync, readdirSync, rmSync } from "node:fs";
import { join } from "node:path";

import { expect, test, workDir } from "../src/fixtures.ts";
import {
  allClips,
  appendToTimeline,
  clickClip,
  copyFixture,
  importMedia,
  menu,
  newProject,
  queueDialogs,
  waitForSnapshot,
} from "../src/ui.ts";

test("a kept version is restored as one undo step", async ({ page }) => {
  await newProject(page);
  const film = copyFixture("h264-aac.mp4", join(workDir(), "versions"));
  await importMedia(page, [film]);
  const before = await appendToTimeline(page, film);
  const clips = allClips(before).length;

  await menu(page, "file", "project-versions");
  await page.getByTestId("version-name").fill("With the clip");
  await page.getByTestId("keep-version").click();
  const kept = page.locator('[data-testid="project-version"][data-kind="manual"]');
  await expect(kept).toContainText("With the clip");
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("versions-dialog")).toBeHidden();

  await clickClip(page, allClips(before)[0]!.id);
  await page.keyboard.press("Delete");
  await waitForSnapshot(page, (s) => allClips(s).length === 0, "the clip is deleted");

  await menu(page, "file", "project-versions");
  await kept.getByTestId("restore-version").click();
  await expect(page.getByTestId("versions-dialog")).toBeHidden();
  const restored = await waitForSnapshot(page, (s) => allClips(s).length === clips, "the version is back");
  expect(allClips(restored)).toEqual(allClips(before));

  await menu(page, "edit", "undo");
  await waitForSnapshot(page, (s) => allClips(s).length === 0, "undo goes back to before the restore");
  // The replaced state is kept as well.
  await menu(page, "file", "project-versions");
  await expect(page.locator('[data-testid="project-version"][data-kind="beforeRestore"]')).toHaveCount(1);
  await page.keyboard.press("Escape");
});

test("a collected project opens without the original files", async ({ page }, info) => {
  await newProject(page);
  const originals = join(workDir(), `originals-${info.retry}`);
  const target = join(workDir(), `collected-${info.retry}`);
  mkdirSync(target, { recursive: true });
  const film = copyFixture("h264-aac.mp4", originals);
  await importMedia(page, [film]);
  const before = await appendToTimeline(page, film);

  // A toast of an earlier spec has the same button.
  const reveal = page.getByTestId("reveal-exported-file");
  await expect(reveal).toHaveCount(0, { timeout: 15_000 });
  await queueDialogs(page, { kind: "open", value: target });
  await menu(page, "file", "collect-project");
  await expect(reveal).toBeVisible({ timeout: 30_000 });
  const [name] = readdirSync(target);
  const file = join(target, name!, `${name}.cutframe`);
  // The whole list, so a failure shows what is there instead.
  expect(readdirSync(target, { recursive: true })).toContain(join(name!, `${name}.cutframe`));

  // Another project first: the open one may still read the originals.
  await newProject(page);
  await expect(() => rmSync(originals, { recursive: true, force: true })).toPass({ timeout: 10_000 });
  await queueDialogs(page, { kind: "open", value: file });
  await menu(page, "file", "open-project");
  const opened = await waitForSnapshot(page, (s) => s.filePath === file, "the collected project is open");
  expect(allClips(opened)).toHaveLength(allClips(before).length);
  expect(opened.project.media[0]!.path).toBe(join(target, name!, "media", "h264-aac.mp4"));
  // The media check runs after opening; it must not find anything missing.
  await expect(
    page.locator('[data-testid="media-item"] [data-testid="media-poster"]').first(),
  ).toHaveAttribute("data-state", "loaded", { timeout: 30_000 });
  await expect(page.getByTestId("media-missing-notice")).toBeHidden();
});
