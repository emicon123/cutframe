/**
 * Scenario 3 (design `e2e-testing.md` §5): add to the timeline, select, move, trim, split, delete,
 * undo/redo, each checked in the model snapshot. The timeline is a canvas: clip rectangles come
 * from `__cutframeE2E.timeline`.
 */
import type { ProjectSnapshot } from "../src/api.ts";
import { FLICKS_PER_SECOND } from "../src/api.ts";
import { expect, test } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import {
  appendToTimeline,
  clickClip,
  clickRuler,
  clipBox,
  drag,
  importMedia,
  mainTrack,
  newProject,
  snapshot,
  waitForSnapshot,
} from "../src/ui.ts";

const SECOND = FLICKS_PER_SECOND;
/** One frame at the default 30 fps; drags land on whole frames (and may snap a little). */
const FRAME = SECOND / 30;
const near = (actual: number, expected: number, frames = 3) => Math.abs(actual - expected) <= frames * FRAME;

const clips = (s: ProjectSnapshot) => mainTrack(s).clips;

test("edit clips on the timeline and undo/redo every step", async ({ page }) => {
  await newProject(page);
  const file = fixture("numbered-gop.mp4"); // 2 s, video only
  await importMedia(page, [file]);
  await appendToTimeline(page, file);
  const added = await appendToTimeline(page, file);
  const [a, b] = clips(added);
  expect(clips(added)).toHaveLength(2);
  expect(a!.start).toBe(0);
  expect(b!.start).toBe(a!.duration);
  expect(near(a!.duration, 2 * SECOND)).toBe(true);

  // Select: the toolbar's Delete is enabled only with a selection.
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("action-delete")).toBeDisabled();
  await clickClip(page, a!.id);
  await expect(page.getByTestId("action-delete")).toBeEnabled();

  // Move: with the magnetic main track off, drag the second clip 1 s to the right.
  await page.getByTestId("action-magnetic").click();
  const fpp = (await page.evaluate(() => window.__cutframeE2E!.timeline.viewport()!)).flicksPerPixel;
  const boxB = await clipBox(page, b!.id);
  await drag(page, { x: boxB.centerX, y: boxB.centerY }, { x: boxB.centerX + SECOND / fpp, y: boxB.centerY });
  const moved = await waitForSnapshot(page, (s) => clips(s)[1]!.start !== b!.start, "the clip moved");
  expect(near(clips(moved)[1]!.start, b!.start + SECOND), `moved to ${clips(moved)[1]!.start}`).toBe(true);

  // Trim: drag the first clip's right edge 0.5 s to the left.
  const boxA = await clipBox(page, a!.id);
  const edge = { x: boxA.x + boxA.width - 2, y: boxA.centerY };
  await drag(page, edge, { x: edge.x - SECOND / 2 / fpp, y: edge.y });
  const trimmed = await waitForSnapshot(page, (s) => clips(s)[0]!.duration < a!.duration, "the clip trimmed");
  expect(near(clips(trimmed)[0]!.duration, a!.duration - SECOND / 2)).toBe(true);
  expect(clips(trimmed)[0]!.start).toBe(0);

  // Split the first clip at 0.5 s.
  await clickRuler(page, SECOND / 2);
  await expect
    .poll(async () => near((await page.evaluate(() => window.__cutframeE2E!.playhead())).time, SECOND / 2))
    .toBe(true);
  await clickClip(page, a!.id);
  await page.getByTestId("action-split").click();
  const split = await waitForSnapshot(page, (s) => clips(s).length === 3, "three clips after the split");
  const [left, right] = clips(split);
  expect(near(left!.duration, SECOND / 2)).toBe(true);
  expect(right!.start).toBe(left!.start + left!.duration);

  // Delete the right half.
  await page.keyboard.press("Escape");
  await clickClip(page, right!.id);
  await page.getByTestId("action-delete").click();
  const deleted = await waitForSnapshot(page, (s) => clips(s).length === 2, "two clips after the delete");
  expect(clips(deleted).map((c) => c.id)).not.toContain(right!.id);

  // Undo the delete, redo it, then undo every step back to the two appended clips.
  await page.getByTestId("action-undo").click();
  await waitForSnapshot(page, (s) => clips(s).length === 3, "undo restores the deleted clip");
  await page.getByTestId("action-redo").click();
  await waitForSnapshot(
    page,
    (s) => clips(s).length === 2 && !clips(s).some((c) => c.id === right!.id),
    "redo",
  );
  const steps = (await snapshot(page)).history.current - added.history.current;
  for (let i = 0; i < steps; i++) await page.getByTestId("action-undo").click();
  const back = await waitForSnapshot(
    page,
    (s) => s.history.current === added.history.current,
    "back to the start",
  );
  expect(clips(back).map(({ id, start, duration }) => ({ id, start, duration }))).toEqual(
    clips(added).map(({ id, start, duration }) => ({ id, start, duration })),
  );
  expect(back.history.canRedo).toBe(true);
});
