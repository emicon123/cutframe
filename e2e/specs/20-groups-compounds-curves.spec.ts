/**
 * Task 0640 (design `compound-group-speed-curves.md` §9): clip groups, speed curves and compound
 * clips. While a compound clip is open the snapshot shows the inside of it, but saving and
 * exporting always cover the whole project.
 */
import { existsSync } from "node:fs";
import { join } from "node:path";

import type { Page } from "@playwright/test";

import { FLICKS_PER_SECOND, type ProjectSnapshot } from "../src/api.ts";
import { ffprobe } from "../src/ffprobe.ts";
import { expect, test, workDir } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import { compareFrames, expectFramesMatch, type Frame, litShare, readPreview } from "../src/preview.ts";
import {
  allClips,
  appendToTimeline,
  clickClip,
  clickRuler,
  clipBox,
  drag,
  goHome,
  importMedia,
  mainTrack,
  menu,
  newProject,
  queueDialogs,
  snapshot,
  waitForSnapshot,
} from "../src/ui.ts";

const SECOND = FLICKS_PER_SECOND;
const FRAME = SECOND / 30;
const near = (actual: number, expected: number, frames = 3) => Math.abs(actual - expected) <= frames * FRAME;

const main = (s: ProjectSnapshot) => mainTrack(s).clips;
const depth = (s: ProjectSnapshot) => s.project.openCompounds.length;
const compoundOf = (s: ProjectSnapshot) => main(s).find((clip) => clip.source.kind === "compound");
const flicksPerPixel = async (page: Page) =>
  (await page.evaluate(() => window.__cutframeE2E!.timeline.viewport()!)).flicksPerPixel;

/** Double-clicks a clip on its name line, above the volume line. */
async function openClip(page: Page, id: string): Promise<ProjectSnapshot> {
  const before = depth(await snapshot(page));
  const box = await clipBox(page, id);
  await page.mouse.dblclick(box.centerX, box.y + 16);
  return waitForSnapshot(page, (s) => depth(s) === before + 1, "the compound clip open");
}

/** The paused preview once the seek has landed: two reads in a row show the same, lit picture. */
async function settledPreview(page: Page): Promise<Frame> {
  let last = await readPreview(page);
  await expect
    .poll(
      async () => {
        const next = await readPreview(page);
        const same = litShare(next) > 0.1 && compareFrames(last, next).max === 0;
        last = next;
        return same;
      },
      { message: "a settled preview", intervals: [500], timeout: 20_000 },
    )
    .toBe(true);
  return last;
}

/** `count` copies of `file` on the main track, the first two combined into a compound clip. */
async function combineFirstTwo(page: Page, file: string, count: number): Promise<ProjectSnapshot> {
  await newProject(page);
  await importMedia(page, [file]);
  for (let i = 0; i < count; i++) await appendToTimeline(page, file);
  await page.getByTestId("action-zoom-to-fit").click();
  const [a, b] = main(await snapshot(page));
  await page.keyboard.press("Escape");
  await clickClip(page, a!.id);
  await clickClip(page, b!.id, ["Control"]);
  await page.keyboard.press("Alt+g");
  return waitForSnapshot(page, (s) => compoundOf(s) !== undefined, "the compound clip");
}

/** Exports the project as 720p H.264 from the top bar and returns the file's length in seconds. */
async function exportedSeconds(page: Page, name: string): Promise<number> {
  await page.getByTestId("action-export").click();
  await expect(page.getByTestId("export-dialog")).toBeVisible();
  // The dialog's times are times of the main timeline, so the compound is left first.
  expect(depth(await snapshot(page))).toBe(0);
  await page.getByTestId("export-target-video").click();
  await page.getByTestId("export-file-name").fill(name);
  await page.getByTestId("export-folder").fill(workDir());
  if (!(await page.getByTestId("export-resolution").isVisible()))
    await page.getByTestId("export-custom-toggle").click();
  await page.getByTestId("export-resolution").selectOption("p720");
  await page.getByTestId("export-codec").selectOption("h264");
  await page.getByTestId("export-start").click();
  const done = page.getByTestId("export-done");
  await expect(done).toBeVisible({ timeout: 180_000 });
  const path = (await done.getAttribute("data-path"))!;
  expect(path).toContain(name);
  return Number(ffprobe(path).format.duration);
}

test("grouped clips select and move together, and ungroup", async ({ page }) => {
  await newProject(page);
  const file = fixture("numbered-gop.mp4"); // 2 s
  await importMedia(page, [file]);
  await appendToTimeline(page, file);
  await page.getByTestId("action-magnetic").click();
  await page.getByTestId("action-add-text").click();
  const added = await waitForSnapshot(page, (s) => allClips(s).length === 2, "a title over the clip");
  const video = main(added)[0]!;
  const title = allClips(added).find((clip) => clip.source.kind === "text")!;
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");

  await clickClip(page, video.id);
  await clickClip(page, title.id, ["Control"]);
  await page.keyboard.press("Control+g");
  const grouped = await waitForSnapshot(page, (s) => allClips(s).every((clip) => clip.group), "a group");
  expect(new Set(allClips(grouped).map((clip) => clip.group)).size).toBe(1);

  // One member dragged takes the other along.
  await page.keyboard.press("Escape");
  const box = await clipBox(page, video.id);
  const dx = SECOND / (await flicksPerPixel(page));
  await drag(page, { x: box.centerX, y: box.centerY }, { x: box.centerX + dx, y: box.centerY });
  const moved = await waitForSnapshot(page, (s) => main(s)[0]!.start > 0, "the group moved");
  const by = main(moved)[0]!.start - video.start;
  expect(near(by, SECOND), `moved by ${by}`).toBe(true);
  expect(allClips(moved).find((clip) => clip.id === title.id)!.start).toBe(title.start + by);

  await page.keyboard.press("Control+Shift+g");
  await waitForSnapshot(page, (s) => allClips(s).every((clip) => !clip.group), "no group");
});

test("a speed curve preset changes the length and one undo takes it back", async ({ page }) => {
  await newProject(page);
  const file = fixture("numbered-gop.mp4");
  await importMedia(page, [file]);
  const added = await appendToTimeline(page, file);
  const clip = main(added)[0]!;
  await clickClip(page, clip.id);
  await page.getByTestId("speed-tab-curve").click();
  await expect(page.getByTestId("speed-curve-editor")).toBeVisible();
  // Opening the tab only shows the curve.
  expect((await snapshot(page)).history.current).toBe(added.history.current);

  await page.getByTestId("speed-curve-preset-hero").click();
  const curved = await waitForSnapshot(page, (s) => main(s)[0]!.speedCurve != null, "a speed curve");
  expect(main(curved)[0]!.duration).not.toBe(clip.duration);
  expect(curved.history.current).toBe(added.history.current + 1);

  await page.getByTestId("action-undo").click();
  const back = await waitForSnapshot(page, (s) => main(s)[0]!.speedCurve == null, "no curve after undo");
  expect(main(back)[0]!.duration).toBe(clip.duration);
});

test("combine, open, trim inside, leave, undo from outside, uncombine", async ({ page }) => {
  const combined = await combineFirstTwo(page, fixture("numbered-gop.mp4"), 3);
  const compound = compoundOf(combined)!;
  const total = combined.project.duration;
  expect(main(combined)).toHaveLength(2);
  expect(compound.start).toBe(0);
  expect(near(compound.duration, 4 * SECOND)).toBe(true);
  expect(compound.source.clipCount).toBe(2);

  // Inside: the two clips, nothing selected, the way back above the tracks.
  const opened = await openClip(page, compound.id);
  expect(main(opened)).toHaveLength(2);
  expect(opened.project.openCompounds).toEqual([{ clip: compound.id, name: compound.name }]);
  await expect(page.getByTestId("compound-breadcrumb")).toBeVisible();
  await expect(page.getByTestId("action-delete")).toBeDisabled();

  // Trim the last clip inside by 1 s.
  const last = main(opened)[1]!;
  const box = await clipBox(page, last.id);
  const dx = SECOND / (await flicksPerPixel(page));
  const edge = { x: box.x + box.width - 2, y: box.centerY };
  await drag(page, edge, { x: edge.x - dx, y: edge.y });
  const trimmed = await waitForSnapshot(page, (s) => main(s)[1]!.duration < last.duration, "trimmed inside");
  const cut = last.duration - main(trimmed)[1]!.duration;
  expect(near(cut, SECOND), `cut ${cut}`).toBe(true);

  // Outside the compound got shorter by the same, and the clip after it followed.
  await page.getByTestId("compound-level-0").click();
  const left = await waitForSnapshot(page, (s) => depth(s) === 0, "the main timeline");
  await expect(page.getByTestId("compound-breadcrumb")).toHaveCount(0);
  expect(near(compoundOf(left)!.duration, compound.duration - cut, 1)).toBe(true);
  expect(near(left.project.duration, total - cut, 1)).toBe(true);

  // Undo from outside opens the timeline it changes.
  await page.getByTestId("action-undo").click();
  const undone = await waitForSnapshot(page, (s) => depth(s) === 1, "undo opens the compound");
  expect(main(undone)[1]!.duration).toBe(last.duration);
  await page.getByTestId("compound-level-0").click();
  const restored = await waitForSnapshot(page, (s) => depth(s) === 0, "the main timeline again");
  expect(restored.project.duration).toBe(total);

  await clickClip(page, compound.id);
  await page.keyboard.press("Alt+Shift+g");
  const apart = await waitForSnapshot(page, (s) => compoundOf(s) === undefined, "uncombined");
  expect(main(apart)).toHaveLength(3);
  expect(apart.project.duration).toBe(total);
});

test("a retimed compound clip says why it cannot be uncombined", async ({ page }) => {
  const compound = compoundOf(await combineFirstTwo(page, fixture("numbered-gop.mp4"), 2))!;
  await clickClip(page, compound.id);
  await page.getByTestId("speed-tab-curve").click();
  await page.getByTestId("speed-curve-preset-bullet").click();
  const curved = await waitForSnapshot(page, (s) => compoundOf(s)?.speedCurve != null, "a curve on it");
  await menu(page, "edit", "uncombine");
  await expect(page.getByRole("status").filter({ hasText: "1×" })).toBeVisible();
  expect((await snapshot(page)).history.current).toBe(curved.history.current);
});

test("save, reopen and export with a compound clip open cover the whole project", async ({ page }) => {
  test.setTimeout(240_000);
  const combined = await combineFirstTwo(page, fixture("h264-aac.mp4"), 3); // 3 x 1 s
  const compound = compoundOf(combined)!;
  await openClip(page, compound.id);

  const file = join(workDir(), "compound-open.cutframe");
  await queueDialogs(page, { kind: "save", value: file });
  await menu(page, "file", "save");
  await waitForSnapshot(page, (s) => s.filePath === file && !s.dirty, "saved");
  expect(depth(await snapshot(page))).toBe(1);

  await goHome(page);
  await page.locator(`[data-testid="recent-project"][data-path="${file.replaceAll("\\", "\\\\")}"]`).click();
  await expect(page.getByTestId("editor")).toBeVisible();
  const reopened = await waitForSnapshot(page, (s) => s.filePath === file, "the project open again");
  expect(depth(reopened)).toBe(0);
  expect(main(reopened).map(({ id, start, duration }) => ({ id, start, duration }))).toEqual(
    main(combined).map(({ id, start, duration }) => ({ id, start, duration })),
  );

  const inside = await openClip(page, compound.id);
  expect(main(inside)).toHaveLength(2);
  const seconds = await exportedSeconds(page, "e2e-compound-open");
  expect(seconds).toBeGreaterThan(2.9);
  expect(seconds).toBeLessThan(3.1);
});

test("phone footage: a compound shows the same picture and exports with a curve on it", async ({ page }) => {
  test.setTimeout(300_000);
  const dir = process.env.CUTFRAME_TEST_MEDIA;
  const file = dir ? join(dir, "phone-1080p-h264-sdr-30s.mp4") : "";
  test.skip(!dir || !existsSync(file), "CUTFRAME_TEST_MEDIA has no phone-1080p-h264-sdr-30s.mp4");
  await newProject(page);
  await importMedia(page, [file]);
  await appendToTimeline(page, file);
  await page.getByTestId("action-zoom-to-fit").click();
  await clickRuler(page, 5 * SECOND);
  const before = await settledPreview(page);
  await page.keyboard.press("Escape");
  await page.keyboard.press("Control+a");
  await page.keyboard.press("Alt+g");
  const combined = await waitForSnapshot(page, (s) => compoundOf(s) !== undefined, "the compound clip");
  expectFramesMatch(before, await settledPreview(page));

  await clickClip(page, compoundOf(combined)!.id);
  await page.getByTestId("speed-tab-curve").click();
  await page.getByTestId("speed-curve-preset-montage").click();
  const curved = await waitForSnapshot(page, (s) => compoundOf(s)?.speedCurve != null, "a curve on it");
  const seconds = await exportedSeconds(page, "e2e-compound-curve");
  expect(Math.abs(seconds - curved.project.duration / SECOND)).toBeLessThan(0.1);
});
