/**
 * Task 0560 (design `compositing.md` §2, e2e): a circle mask from the inspector's Mask section
 * adds the `mask` instance to the clip, and the preview keeps the centre of the frame while the
 * top edge (outside the default circle) goes dark.
 */
import { expect, test } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import { type Frame, readDrawnPreview, readPreview, savePreview } from "../src/preview.ts";
import {
  appendToTimeline,
  clickClip,
  importMedia,
  mainTrack,
  newProject,
  waitForSnapshot,
} from "../src/ui.ts";

/** Brightest channel of the pixel at fractions `(fx, fy)` of the frame. */
function level(frame: Frame, fx: number, fy: number): number {
  const x = Math.min(frame.width - 1, Math.floor(fx * frame.width));
  const y = Math.min(frame.height - 1, Math.floor(fy * frame.height));
  const i = (y * frame.width + x) * 4;
  return Math.max(frame.rgba[i] ?? 0, frame.rgba[i + 1] ?? 0, frame.rgba[i + 2] ?? 0);
}

test("a circle mask from the inspector hides the outside of the clip", async ({ page }, testInfo) => {
  await newProject(page);
  const file = fixture("h264-aac.mp4"); // testsrc2: bright almost everywhere
  await importMedia(page, [file]);
  const added = await appendToTimeline(page, file);
  const clip = mainTrack(added).clips[0]!;
  const before = await readDrawnPreview(page);
  expect(level(before, 0.5, 0.03), "the top edge shows the video").toBeGreaterThan(40);

  // F2.64: the circle tile adds the mask with its defaults.
  await clickClip(page, clip.id);
  await page.getByTestId("inspector-mask-circle").click();
  await waitForSnapshot(
    page,
    (s) => mainTrack(s).clips[0]?.effects?.some((e) => e.effect.id === "mask") === true,
    "mask applied",
  );
  await expect.poll(async () => level(await readPreview(page), 0.5, 0.03)).toBeLessThan(24);
  const masked = await readPreview(page);
  await savePreview(testInfo, "11-mask-circle", masked);
  // Inside the circle the picture is unchanged (the colour bars below the centre are bright).
  expect(Math.abs(level(masked, 0.5, 0.5) - level(before, 0.5, 0.5)), "the centre stays").toBeLessThanOrEqual(6);
  expect(level(masked, 0.5, 0.7), "the bars inside the circle").toBeGreaterThan(40);

  // "None" removes it again.
  await page.getByTestId("inspector-mask-none").click();
  await waitForSnapshot(
    page,
    (s) => mainTrack(s).clips[0]?.effects?.some((e) => e.effect.id === "mask") !== true,
    "mask removed",
  );
  await expect.poll(async () => level(await readPreview(page), 0.5, 0.03)).toBeGreaterThan(40);
});
