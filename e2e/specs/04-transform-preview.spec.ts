/**
 * Scenario 4 (design `e2e-testing.md` §5): transform in the inspector; the preview readback shows
 * the change, and undo brings back the same frame (golden-frame tolerance).
 */
import { expect, test } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import {
  compareFrames,
  expectFramesMatch,
  litShare,
  meanColor,
  readDrawnPreview,
  readPreview,
  savePreview,
} from "../src/preview.ts";
import {
  appendToTimeline,
  clickClip,
  importMedia,
  mainTrack,
  newProject,
  waitForSnapshot,
} from "../src/ui.ts";

test("scale and position in the inspector change the preview frame", async ({ page }, testInfo) => {
  await newProject(page);
  const file = fixture("h264-aac.mp4"); // 1 s 64x64 testsrc2, fitted into the 16:9 frame
  await importMedia(page, [file]);
  const added = await appendToTimeline(page, file);
  const clip = mainTrack(added).clips[0]!;

  const before = await readDrawnPreview(page);
  await savePreview(testInfo, "04-transform-before", before);
  // A square picture fitted into 16:9 covers the middle 9/16 of the width, edge to edge vertically.
  expect(litShare(before)).toBeGreaterThan(0.45);
  expect(litShare(before, 0, 0, 0.15, 1)).toBeLessThan(0.02);

  await clickClip(page, clip.id);
  await expect(page.getByTestId("inspector-scale-x")).toBeVisible();
  const scale = page.getByTestId("inspector-scale-x");
  await scale.fill("50");
  await scale.press("Enter");
  const scaled = await waitForSnapshot(
    page,
    (s) => s.history.current > added.history.current,
    "scale committed",
  );
  testInfo.annotations.push({
    type: "visual",
    description: JSON.stringify(mainTrack(scaled).clips[0]!.visual),
  });

  const half = await readPreview(page);
  await savePreview(testInfo, "04-transform-scale-50", half);
  const share = litShare(half);
  expect(share, "half the size covers about a quarter of the area").toBeGreaterThan(
    litShare(before) / 4 - 0.05,
  );
  expect(share).toBeLessThan(litShare(before) / 4 + 0.05);
  expect(litShare(half, 0.4, 0.4, 0.6, 0.6), "still centred").toBeGreaterThan(0.9);

  const x = page.getByTestId("inspector-position-x");
  await x.fill("480");
  await x.press("Enter");
  await waitForSnapshot(page, (s) => s.history.current > scaled.history.current, "position committed");
  const movedFrame = await readPreview(page);
  await savePreview(testInfo, "04-transform-moved", movedFrame);
  expect(compareFrames(half, movedFrame).matches).toBe(false);
  const leftHalf = meanColor(movedFrame, 0, 0, 0.5, 1);
  const rightHalf = meanColor(movedFrame, 0.5, 0, 1, 1);
  expect(rightHalf.r + rightHalf.g + rightHalf.b, "moved to the right").toBeGreaterThan(
    leftHalf.r + leftHalf.g + leftHalf.b,
  );

  // Undo both edits: the frame is the original one again.
  await page.getByTestId("action-undo").click();
  await page.getByTestId("action-undo").click();
  await waitForSnapshot(page, (s) => s.history.current === added.history.current, "both edits undone");
  const restored = await readPreview(page);
  await savePreview(testInfo, "04-transform-undone", restored);
  expectFramesMatch(before, restored);
});
