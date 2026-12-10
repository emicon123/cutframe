/**
 * Task 0600 (design `stickers-shapes.md` §9): own animated stickers loop across a stretched clip
 * and survive save/reload; shapes render fill and stroke, the inspector edits them with undo/redo,
 * and an H.264 export contains the shapes. The stickers come from the generated test media
 * (`scripts/generate-testmedia.ps1`); without `CUTFRAME_TEST_MEDIA` that test skips.
 */
import { existsSync } from "node:fs";
import { join } from "node:path";

import type { Page } from "@playwright/test";

import { FLICKS_PER_SECOND, type ProjectSnapshot } from "../src/api.ts";
import { expect, test, workDir } from "../src/fixtures.ts";
import { ffprobe, firstFrame } from "../src/ffprobe.ts";
import type { Frame } from "../src/preview.ts";
import { compareFrames, expectFramesMatch, litShare, readPreview, savePreview } from "../src/preview.ts";
import {
  allClips,
  clickClip,
  clickRuler,
  clipBox,
  drag,
  goHome,
  mediaItem,
  menu,
  newProject,
  playhead,
  queueDialogs,
  waitForSnapshot,
} from "../src/ui.ts";

const SECOND = FLICKS_PER_SECOND;
/** One frame at the default 30 fps: ruler clicks and drags land on whole frames. */
const FRAME = SECOND / 30;
const SHAPE_KINDS = ["rectangle", "ellipse", "arrow", "line"] as const;

type ShapeStyleSnapshot = {
  kind: string;
  size: { x: number; y: number };
  cornerRadius: number | null;
  fill: unknown;
  stroke: unknown;
};

/** The style of the shape clip `id` in a snapshot. */
function shapeStyle(state: ProjectSnapshot, id: string): ShapeStyleSnapshot {
  const clip = allClips(state).find((candidate) => candidate.id === id)!;
  return clip.source.style as ShapeStyleSnapshot;
}

/** The preview frame once it stopped changing: the playhead move has reached the renderer. */
async function settledPreview(page: Page): Promise<Frame> {
  let last = await readPreview(page);
  for (let attempt = 0; attempt < 20; attempt++) {
    await page.waitForTimeout(100);
    const next = await readPreview(page);
    if (compareFrames(last, next).matches) return next;
    last = next;
  }
  return last;
}

/** Moves the playhead to `time` and answers the settled preview frame. */
async function stillAt(page: Page, time: number): Promise<Frame> {
  await clickRuler(page, time);
  await expect
    .poll(async () => Math.abs((await playhead(page)).time - time) <= FRAME, {
      message: `playhead near ${time}`,
    })
    .toBe(true);
  return settledPreview(page);
}

test("animated stickers loop across a stretched clip and survive save/reload", async ({ page }, testInfo) => {
  test.setTimeout(240_000);
  const dir = process.env.CUTFRAME_TEST_MEDIA;
  const gif = dir ? join(dir, "sticker-animated-gif-3s.gif") : "";
  const webp = dir ? join(dir, "sticker-animated-webp-3s.webp") : "";
  test.skip(
    !dir || !existsSync(gif) || !existsSync(webp),
    "CUTFRAME_TEST_MEDIA is not set to the folder with the sticker-animated-* files",
  );

  await newProject(page);
  // F2.73: the media bin's + menu imports the sticker and places a looping clip at the playhead.
  await queueDialogs(page, { kind: "open", value: [gif] });
  await page.getByTestId("media-add-menu").click();
  await page.getByTestId("media-add-sticker").click();
  const placed = await waitForSnapshot(
    page,
    (s) => allClips(s).filter((clip) => clip.source.loopLen !== undefined).length === 1,
    "the GIF sticker placed",
  );
  const gifMedia = placed.project.media.find((m) => m.fileName === "sticker-animated-gif-3s.gif");
  expect(gifMedia?.animated).toBe(true);
  await expect(mediaItem(page, "sticker-animated-gif-3s.gif").getByTestId("media-animated")).toBeVisible();

  // The loop length is the media duration: one full animation (3 s of 12 fps frames).
  const sticker = allClips(placed).find((clip) => clip.source.loopLen !== undefined)!;
  expect(sticker.start).toBe(0);
  expect(sticker.source.loopLen).toBe(3 * SECOND);
  expect(sticker.duration).toBe(3 * SECOND);

  // Stretch it to 6 s: a looping still extends over its loop (F2.73/F2.74).
  await clickClip(page, sticker.id);
  const fpp = (await page.evaluate(() => window.__cutframeE2E!.timeline.viewport()!)).flicksPerPixel;
  const box = await clipBox(page, sticker.id);
  const edge = { x: box.x + box.width - 2, y: box.centerY };
  await drag(page, edge, { x: edge.x + (3 * SECOND) / fpp, y: edge.y });
  const stretched = await waitForSnapshot(
    page,
    (s) => allClips(s).find((clip) => clip.id === sticker.id)!.duration > 5.5 * SECOND,
    "the sticker stretched",
  );
  const long = allClips(stretched).find((clip) => clip.id === sticker.id)!;
  expect(long.source.loopLen).toBe(3 * SECOND);
  expect(long.source.sourceIn).toBe(0);

  // 2 s and 5 s are one loop apart: the frames are identical. 1 s is another phase.
  const phase = await stillAt(page, 2 * SECOND);
  const otherPhase = await stillAt(page, SECOND);
  await savePreview(testInfo, "11-sticker-loop-phase", phase);
  expect(compareFrames(phase, otherPhase).matches, "the sticker animates").toBe(false);
  const wrapped = await stillAt(page, 5 * SECOND);
  expectFramesMatch(phase, wrapped);

  // Save and reopen: the loop length and the stretched length are in the project file (schema v11).
  const file = join(workDir(), "stickers-shapes.cutframe");
  await queueDialogs(page, { kind: "save", value: file });
  await menu(page, "file", "save");
  await waitForSnapshot(page, (s) => s.filePath === file && !s.dirty, "saved");
  await goHome(page);
  await page
    .locator(`[data-testid="recent-project"][data-path="${file.replaceAll("\\", "\\\\")}"]`)
    .click();
  const reopened = await waitForSnapshot(page, (s) => s.filePath === file, "reopened");
  const reloaded = allClips(reopened).find((clip) => clip.id === sticker.id)!;
  expect(reloaded.source.loopLen).toBe(3 * SECOND);
  expect(reloaded.duration).toBe(long.duration);

  // The animated WebP goes through the same flow and is a looping clip too (ADR-0012).
  await queueDialogs(page, { kind: "open", value: [webp] });
  await page.getByTestId("media-add-menu").click();
  await page.getByTestId("media-add-sticker").click();
  const withWebp = await waitForSnapshot(
    page,
    (s) => allClips(s).filter((clip) => clip.source.loopLen !== undefined).length === 2,
    "the WebP sticker placed",
  );
  const webpMedia = withWebp.project.media.find((m) => m.fileName === "sticker-animated-webp-3s.webp");
  expect(webpMedia?.animated).toBe(true);
  await expect(mediaItem(page, "sticker-animated-webp-3s.webp").getByTestId("media-animated")).toBeVisible();
  const webpClip = allClips(withWebp).find((clip) => clip.source.media === webpMedia!.id)!;
  expect(webpClip.source.loopLen).toBe(webpClip.duration);
  expect(webpClip.source.loopLen).toBeGreaterThan(2.9 * SECOND);
});

/** Picks `kind` from the timeline's Shape menu (the menu closes after each pick). */
async function addShape(page: Page, kind: string): Promise<void> {
  // A menu that was just used stays in the DOM for its closing animation; its items are not
  // clickable any more, so wait for it to go first.
  await expect(page.locator("[role=menu]")).toHaveCount(0);
  const item = page.getByTestId(`timeline-add-shape-${kind}`);
  for (let attempt = 0; attempt < 3 && !(await item.isVisible()); attempt++) {
    await page.getByTestId("timeline-add-shape").click();
    await item.waitFor({ state: "visible", timeout: 2000 }).catch(() => undefined);
  }
  await item.click();
}

test("shapes render, edit with undo/redo and export", async ({ page }, testInfo) => {
  test.setTimeout(240_000);
  await newProject(page);
  // F2.75: one shape of each kind from the timeline's Shape menu.
  for (const [index, kind] of SHAPE_KINDS.entries()) {
    await addShape(page, kind);
    await waitForSnapshot(
      page,
      (s) => allClips(s).filter((clip) => clip.source.kind === "shape").length === index + 1,
      `the ${kind} added`,
    );
  }
  const added = await waitForSnapshot(
    page,
    (s) => allClips(s).filter((clip) => clip.source.kind === "shape").length === 4,
    "four shapes",
  );
  const kinds = allClips(added)
    .filter((clip) => clip.source.kind === "shape")
    .map((clip) => shapeStyle(added, clip.id).kind);
  expect(kinds.sort()).toEqual([...SHAPE_KINDS].sort());

  // The rectangle: switch the stroke on, then make it wider. Two history entries.
  const rectangle = allClips(added).find((clip) => shapeStyle(added, clip.id).kind === "rectangle")!;
  await clickClip(page, rectangle.id);
  await page.getByTestId("inspector-shape-stroke-switch").click();
  const stroked = await waitForSnapshot(
    page,
    (s) => shapeStyle(s, rectangle.id).stroke !== null,
    "stroke on",
  );
  expect((shapeStyle(stroked, rectangle.id).stroke as { width: number }).width).toBeCloseTo(0.002, 6);

  const width = page.getByTestId("inspector-shape-width");
  await width.fill("60");
  await width.press("Enter");
  const widened = await waitForSnapshot(
    page,
    (s) => shapeStyle(s, rectangle.id).size.x > 0.59,
    "width 60 %",
  );
  expect(shapeStyle(widened, rectangle.id).size.x).toBeCloseTo(0.6, 3);

  // The preview shows the shapes over the background.
  const frame = await stillAt(page, SECOND);
  await savePreview(testInfo, "10-shapes", frame);
  expect(litShare(frame), "the shapes cover part of the frame").toBeGreaterThan(0.05);

  // Undo the width, then the stroke; redo both.
  await page.getByTestId("action-undo").click();
  const undoneWidth = await waitForSnapshot(
    page,
    (s) => shapeStyle(s, rectangle.id).size.x < 0.59,
    "width undone",
  );
  expect(shapeStyle(undoneWidth, rectangle.id).size.x).toBeCloseTo(0.4, 3);
  expect(shapeStyle(undoneWidth, rectangle.id).stroke).not.toBeNull();
  await page.getByTestId("action-undo").click();
  const undoneStroke = await waitForSnapshot(
    page,
    (s) => shapeStyle(s, rectangle.id).stroke === null,
    "stroke undone",
  );
  expect(shapeStyle(undoneStroke, rectangle.id).stroke).toBeNull();
  await page.getByTestId("action-redo").click();
  await page.getByTestId("action-redo").click();
  const redone = await waitForSnapshot(
    page,
    (s) => shapeStyle(s, rectangle.id).stroke !== null && shapeStyle(s, rectangle.id).size.x > 0.59,
    "both edits redone",
  );
  expect(shapeStyle(redone, rectangle.id).size.x).toBeCloseTo(0.6, 3);

  // Export the 5-second shape scene (the default shape length) at 720p and read its first frame.
  await page.getByTestId("action-export").click();
  await expect(page.getByTestId("export-dialog")).toBeVisible();
  await page.getByTestId("export-target-video").click();
  await page.getByTestId("export-file-name").fill("e2e-stickers-shapes");
  await page.getByTestId("export-folder").fill(workDir());
  if (!(await page.getByTestId("export-resolution").isVisible()))
    await page.getByTestId("export-custom-toggle").click();
  await page.getByTestId("export-resolution").selectOption("p720");
  await page.getByTestId("export-codec").selectOption("h264");
  await page.getByTestId("export-start").click();
  const done = page.getByTestId("export-done");
  await expect(done).toBeVisible({ timeout: 180_000 });
  const path = (await done.getAttribute("data-path"))!;

  const probe = ffprobe(path);
  const video = probe.streams.find((stream) => stream.codec_type === "video")!;
  expect(video).toMatchObject({ codec_name: "h264", width: 1280, height: 720 });
  // 5 s at the project's 30 fps, give or take the last frame.
  expect(Number(video.nb_frames)).toBeGreaterThanOrEqual(148);
  expect(Number(video.nb_frames)).toBeLessThanOrEqual(152);
  const exported = firstFrame(path);
  expect(litShare(exported), "the exported still holds the shapes").toBeGreaterThan(0.05);
});
