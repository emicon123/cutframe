/**
 * The horizontal scrollbar under the timeline lanes: zoomed in, dragging its thumb scrolls the
 * view, and a scroll from elsewhere (Shift + wheel on the canvas) moves the thumb.
 */
import { expect, test } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import { appendToTimeline, importMedia, newProject } from "../src/ui.ts";

const viewport = (page: import("@playwright/test").Page) =>
  page.evaluate(() => window.__cutframeE2E!.timeline.viewport()!);

test("the timeline scrolls with its horizontal scrollbar", async ({ page }) => {
  await newProject(page);
  const file = fixture("numbered-gop.mp4"); // 2 s
  await importMedia(page, [file]);
  for (let i = 0; i < 4; i++) await appendToTimeline(page, file);

  // Zoom in (Ctrl + wheel) until the 8 s timeline is far wider than the lanes.
  const canvas = page.getByTestId("timeline-canvas");
  const box = (await canvas.boundingBox())!;
  // Anchored at the left edge, so the view stays at 0 and the thumb at the start of the bar.
  await page.mouse.move(box.x + 1, box.y + box.height / 2);
  await page.keyboard.down("Control");
  for (let i = 0; i < 6; i++) await page.mouse.wheel(0, -400);
  await page.keyboard.up("Control");
  const zoomed = await viewport(page);

  const scrollbar = page.getByTestId("timeline-scrollbar");
  await expect(scrollbar).toBeVisible();
  const overflow = await scrollbar.evaluate((el) => el.scrollWidth - el.clientWidth);
  expect(overflow, "zoomed in, the scrollbar has somewhere to go").toBeGreaterThan(200);

  // Drag the thumb right: the view scrolls.
  const bar = (await scrollbar.boundingBox())!;
  const y = bar.y + bar.height / 2;
  // Past the left arrow button (~17 px), on the thumb.
  await page.mouse.move(bar.x + 40, y);
  await page.mouse.down();
  await page.mouse.move(bar.x + bar.width / 2, y, { steps: 8 });
  await page.mouse.up();
  await expect.poll(async () => (await viewport(page)).scroll).toBeGreaterThan(zoomed.scroll);
  const dragged = await viewport(page);
  expect(dragged.flicksPerPixel, "scrolling keeps the zoom").toBe(zoomed.flicksPerPixel);
  await page.screenshot({ path: "results/timeline-scrollbar.png" });

  // Scroll back with Shift + wheel on the canvas: the thumb follows.
  const before = await scrollbar.evaluate((el) => el.scrollLeft);
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.keyboard.down("Shift");
  await page.mouse.wheel(0, -300);
  await page.keyboard.up("Shift");
  await expect.poll(() => scrollbar.evaluate((el) => el.scrollLeft)).toBeLessThan(before);
  const view = await viewport(page);
  const left = await scrollbar.evaluate((el) => el.scrollLeft);
  expect(Math.abs(left - view.scroll / view.flicksPerPixel)).toBeLessThan(1.5);
});
