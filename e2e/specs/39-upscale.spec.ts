/**
 * Video upscaling (F4.05, design `video-upscaling.md`): a background job makes the clip's video twice as
 * large, the eye and *Compare* show the original, every step is one undo, and the export draws the
 * larger picture. The e2e build has a tiny made-up model that also runs on WARP, so this checks that
 * its picture is shown, not that it looks better.
 */
import { spawnSync } from "node:child_process";

import type { Page } from "@playwright/test";

import { FLICKS_PER_SECOND } from "../src/api.ts";
import { ffprobe } from "../src/ffprobe.ts";
import { expect, test, workDir } from "../src/fixtures.ts";
import { FFMPEG, fixture } from "../src/paths.ts";
import {
  compareFrames,
  expectFramesMatch,
  type Frame,
  psnr,
  readPreview,
  savePreview,
  settledPreview,
} from "../src/preview.ts";
import {
  appendToTimeline,
  clickClip,
  clickRuler,
  clipBox,
  exportDone,
  importMedia,
  mainTrack,
  newProject,
  waitForSnapshot,
} from "../src/ui.ts";

type Snapshot = Awaited<ReturnType<typeof newProject>>;
const upscale = (s: Snapshot) => mainTrack(s).clips[0]!.upscale ?? null;
const enhancedFiles = (s: Snapshot) => s.project.media.filter((m) => m.patch);

/** The part of `frame` between two fractions of its width. */
function columns(frame: Frame, from: number, to: number): Frame {
  const [left, right] = [Math.round(from * frame.width), Math.round(to * frame.width)];
  const rows = Array.from({ length: frame.height }, (_, y) =>
    frame.rgba.subarray((y * frame.width + left) * 4, (y * frame.width + right) * 4),
  );
  return {
    width: right - left,
    height: frame.height,
    rgba: Buffer.concat(rows),
  };
}

/** The frame of a video file at `seconds`, in the size of the preview readback. */
function videoFrame(file: string, seconds: number): Frame {
  const [width, height] = [320, 180];
  const { status, stdout, stderr } = spawnSync(
    FFMPEG,
    ["-v", "error", "-ss", String(seconds), "-i", file, "-frames:v", "1"].concat([
      "-vf",
      `scale=${width}:${height}:flags=area`,
      "-pix_fmt",
      "rgba",
      "-f",
      "rawvideo",
      "-",
    ]),
    { maxBuffer: 1 << 24 },
  );
  if (status !== 0) throw new Error(`ffmpeg: ${stderr.toString()}`);
  return { width, height, rgba: stdout };
}

async function undo(page: Page, check: (s: Snapshot) => boolean, message: string): Promise<Snapshot> {
  await page.getByTestId("action-undo").click();
  return waitForSnapshot(page, check, message);
}

test("a clip is upscaled, compared, switched, undone, removed and exported", async ({ page }, testInfo) => {
  test.setTimeout(300_000);
  await newProject(page);
  const file = fixture("face-pan-2s.mkv"); // 320 x 180
  await importMedia(page, [file]);
  const clip = mainTrack(await appendToTimeline(page, file)).clips[0]!.id;
  await clickClip(page, clip);
  await clickRuler(page, FLICKS_PER_SECOND);
  const original = await settledPreview(page);
  await savePreview(testInfo, "39-original", original);

  // The clip menu brings the section into view.
  const box = await clipBox(page, clip);
  await page.mouse.click(box.x + Math.min(box.width / 2, 40), box.centerY, {
    button: "right",
  });
  await page.getByTestId("timeline-upscale").click();
  await expect(page.getByTestId("upscale-section")).toBeInViewport();
  await expect(page.getByTestId("upscale-size")).toHaveText("320 × 180 → 640 × 360");
  await testInfo.attach("section before", {
    body: await page.getByTestId("upscale-section").screenshot(),
    contentType: "image/png",
  });

  await page.getByTestId("upscale-button").click();
  const done = await waitForSnapshot(page, (s) => upscale(s) !== null, "upscaled", 180_000);
  expect(upscale(done)).toMatchObject({ shown: true, complete: true });
  // The file is media of the project, but not for the media panel.
  expect(enhancedFiles(done)).toMatchObject([{ displayWidth: 640, displayHeight: 360 }]);
  await expect(page.getByTestId("media-bin").getByRole("option")).toHaveCount(1);
  await expect(page.getByTestId("upscale-button")).toHaveCount(0);
  await testInfo.attach("section after", {
    body: await page.getByTestId("upscale-section").screenshot(),
    contentType: "image/png",
  });
  const enhanced = await settledPreview(page);
  await savePreview(testInfo, "39-enhanced", enhanced);
  const change = compareFrames(original, enhanced);
  testInfo.annotations.push({
    type: "difference",
    description: `max ${change.max}, ${change.offByMoreThanOne} of ${change.pixels} pixels`,
  });
  expect(change.matches, "the enhanced picture is another one").toBe(false);

  // Compare: the original left of the middle, the enhanced picture right of it.
  await page.getByTestId("action-compare").click();
  await expect
    .poll(
      async () =>
        compareFrames(columns(original, 0, 0.48), columns(await readPreview(page), 0, 0.48)).matches,
    )
    .toBe(true);
  const split = await settledPreview(page);
  await savePreview(testInfo, "39-compare", split);
  expectFramesMatch(columns(enhanced, 0.52, 1), columns(split, 0.52, 1));
  await page.getByTestId("action-compare").click();
  await expect(page.getByTestId("action-compare")).toHaveAttribute("aria-pressed", "false");

  // The eye: no new run, one undo step.
  await page.getByTestId("upscale-toggle").click();
  await waitForSnapshot(page, (s) => upscale(s)?.shown === false, "the original");
  expectFramesMatch(original, await settledPreview(page));
  await page.getByTestId("upscale-toggle").click();
  await waitForSnapshot(page, (s) => upscale(s)?.shown === true, "the enhanced picture");
  expectFramesMatch(enhanced, await settledPreview(page));
  await undo(page, (s) => upscale(s)?.shown === false, "the original again");
  await undo(page, (s) => upscale(s)?.shown === true, "the enhanced picture again");
  await undo(page, (s) => upscale(s) === null, "nothing was upscaled");
  expectFramesMatch(original, await settledPreview(page));
  await page.getByTestId("action-redo").click();
  await waitForSnapshot(page, (s) => upscale(s)?.shown === true, "upscaled again");
  expectFramesMatch(enhanced, await settledPreview(page));

  // Remove takes the file's entry out of the project too; one undo brings all of it back.
  await page.getByTestId("upscale-remove").click();
  const removed = await waitForSnapshot(page, (s) => upscale(s) === null, "removed");
  expect(enhancedFiles(removed)).toHaveLength(0);
  await expect(page.getByTestId("upscale-button")).toBeEnabled();
  expectFramesMatch(original, await settledPreview(page));
  await undo(page, (s) => upscale(s)?.shown === true, "back after the removal");

  // The export draws the enhanced picture.
  await page.getByTestId("action-export").click();
  await page.getByTestId("export-target-video").click();
  await page.getByTestId("export-file-name").fill("e2e-upscale");
  await page.getByTestId("export-folder").fill(workDir());
  await page.getByTestId("export-start").click();
  const result = exportDone(page, "e2e-upscale");
  await expect(result).toBeVisible({ timeout: 120_000 });
  const path = (await result.getAttribute("data-path"))!;
  expect(Number(ffprobe(path).format.duration)).toBeCloseTo(2, 1);
  const exported = videoFrame(path, 1);
  const [toEnhanced, toOriginal] = [psnr(enhanced, exported), psnr(original, exported)];
  testInfo.annotations.push({
    type: "psnr",
    description: `to enhanced ${toEnhanced.toFixed(1)} dB, to original ${toOriginal.toFixed(1)} dB`,
  });
  expect(toEnhanced).toBeGreaterThan(toOriginal);
});
