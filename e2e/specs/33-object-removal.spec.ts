/**
 * Object removal (F4.03, design `object-removal.md`): a tracked object is taken out of the video by a
 * background job, its place shows the background, and it can be shown again without a new run. The
 * committed `face-pan-2s.mkv` is a 90 px portrait that moves over a plain blue background.
 */
import type { Page } from "@playwright/test";

import { FLICKS_PER_SECOND } from "../src/api.ts";
import { expect, test } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import { expectFramesMatch, type Frame, meanColor, savePreview, settledPreview } from "../src/preview.ts";
import {
  appendToTimeline,
  clickClip,
  clickRuler,
  drag,
  importMedia,
  mainTrack,
  newProject,
  waitForSnapshot,
} from "../src/ui.ts";

type Snapshot = Awaited<ReturnType<typeof newProject>>;
const removals = (s: Snapshot) => mainTrack(s).clips[0]!.removals ?? [];

/** Tracks what is inside the source UV box, drawn on the preview at the playhead. */
async function track(page: Page, clip: string, [u0, v0, u1, v1]: [number, number, number, number]) {
  await page.getByTestId("track-object-button").click();
  await expect
    .poll(() => page.evaluate((id) => window.__cutframeE2E!.preview().region?.clip === id, clip), {
      message: "the engine publishes the clip's source mapping",
    })
    .toBe(true);
  const { dpr, region } = await page.evaluate(() => window.__cutframeE2E!.preview());
  const picture = await page.getByTestId("preview-area").locator("> div.relative").boundingBox();
  if (!picture || !region) throw new Error("no preview picture");
  const at = (u: number, v: number) => ({
    x: picture.x + (region.origin.x + u * region.u.x + v * region.v.x) / dpr,
    y: picture.y + (region.origin.y + u * region.u.y + v * region.v.y) / dpr,
  });
  await drag(page, at(u0, v0), at(u1, v1));
  await waitForSnapshot(page, (s) => s.project.trackedRegions?.length === 1, "object tracked", 90_000);
}

/** The largest difference between the middle of the portrait's place at 1 s and the background beside it. */
function difference(frame: Frame): number {
  const place = meanColor(frame, 0.4, 0.3, 0.6, 0.7);
  const beside = meanColor(frame, 0.05, 0.3, 0.2, 0.7);
  return Math.max(...(["r", "g", "b"] as const).map((c) => Math.abs(place[c] - beside[c])));
}

test("a tracked object disappears from the video and comes back", async ({ page }, testInfo) => {
  test.setTimeout(240_000);
  await newProject(page);
  const file = fixture("face-pan-2s.mkv");
  await importMedia(page, [file]);
  const added = await appendToTimeline(page, file);
  const clip = mainTrack(added).clips[0]!.id;
  await clickClip(page, clip);
  await clickRuler(page, FLICKS_PER_SECOND);
  await expect(page.getByTestId("removal-hint")).toBeVisible();
  await expect(page.getByTestId("removal-button")).toHaveCount(0);
  // At 1.0 s the portrait spans x 115..205, y 45..135 of 320 x 180.
  await track(page, clip, [0.38, 0.28, 0.62, 0.72]);

  await page.getByTestId("removal-area").selectOption("widest");
  await page.getByTestId("removal-button").click();
  const done = await waitForSnapshot(page, (s) => removals(s).length === 1, "object removed", 120_000);
  expect(removals(done)[0]).toMatchObject({ shown: true, complete: true });
  // Its pixels are media of the project, but not for the media panel.
  expect(done.project.media.filter((m) => m.patch)).toHaveLength(1);
  await expect(page.getByTestId("media-bin").getByRole("option")).toHaveCount(1);
  const without = await settledPreview(page);
  await savePreview(testInfo, "removed", without);
  expect(difference(without)).toBeLessThan(6);

  await page.getByTestId("removed-object-toggle").click();
  await waitForSnapshot(page, (s) => removals(s)[0]?.shown === false, "the object is back");
  expect(difference(await settledPreview(page))).toBeGreaterThan(20);

  // One undo step each: hidden again, then as if nothing had been removed.
  await page.getByTestId("action-undo").click();
  await waitForSnapshot(page, (s) => removals(s)[0]?.shown === true, "removed again");
  expectFramesMatch(without, await settledPreview(page));
  await page.getByTestId("action-undo").click();
  await waitForSnapshot(page, (s) => removals(s).length === 0, "the removal is undone");
});
