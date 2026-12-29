/**
 * Auto enhance (F4.04) and cover suggestions (F4.21), design `auto-enhance-cover.md`: one press of
 * Auto enhance changes the picture and one undo brings it back; the export dialog offers frames of
 * the timeline as the cover and uses the clicked one. The committed `face-pan-2s.mkv` is a portrait
 * that moves over a plain blue background.
 */
import { expect, test } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import {
  type Frame,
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

type Snapshot = Awaited<ReturnType<typeof newProject>>;
const adjust = (s: Snapshot) =>
  mainTrack(s).clips[0]?.effects?.find((e) => e.effect.id === "adjust");

/** Mean absolute difference of two frames of one size. */
function difference(a: Frame, b: Frame): number {
  expect([a.width, a.height]).toEqual([b.width, b.height]);
  let sum = 0;
  for (let i = 0; i < a.rgba.length; i++)
    sum += Math.abs((a.rgba[i] ?? 0) - (b.rgba[i] ?? 0));
  return sum / a.rgba.length;
}

test("auto enhance in one undo step, and a suggested cover", async ({
  page,
}, testInfo) => {
  test.setTimeout(180_000);
  await newProject(page);
  const file = fixture("face-pan-2s.mkv");
  await importMedia(page, [file]);
  const added = await appendToTimeline(page, file);
  const before = await readDrawnPreview(page);

  await clickClip(page, mainTrack(added).clips[0]!.id);
  await page.getByTestId("inspector-adjust-auto").click();
  const enhanced = await waitForSnapshot(
    page,
    (s) => adjust(s) !== undefined,
    "auto enhance applied",
  );
  expect(Object.keys(adjust(enhanced)!.params).length).toBeGreaterThan(0);
  await expect
    .poll(async () => difference(before, await readPreview(page)))
    .toBeGreaterThan(1);
  await savePreview(testInfo, "34-enhanced", await readPreview(page));

  await page.keyboard.press("Control+z");
  await waitForSnapshot(
    page,
    (s) => adjust(s) === undefined,
    "undone in one step",
  );
  await expect
    .poll(async () => difference(before, await readPreview(page)))
    .toBeLessThan(0.5);

  await page.getByTestId("action-export").click();
  await expect(page.getByTestId("export-dialog")).toBeVisible();
  await page.getByTestId("export-target-video").click();
  await page.getByTestId("export-cover").selectOption("frame");
  await page.getByTestId("export-suggest-covers").click();
  const covers = page.getByTestId("export-cover-suggestion");
  await expect(covers).toHaveCount(3, { timeout: 60_000 });
  for (const picture of await covers.locator("img").all())
    await expect
      .poll(() =>
        picture.evaluate((img) => (img as HTMLImageElement).naturalWidth),
      )
      .toBeGreaterThan(0);
  const second = covers.nth(1);
  await second.click();
  await expect(second).toHaveAttribute("aria-pressed", "true");
  await page.getByTestId("export-cancel").click();
});
