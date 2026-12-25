/**
 * Auto reframe (F3.40, design `motion-analysis.md`): a wide clip in an upright canvas is made to fill
 * it and keyed so that the face stays in view. The committed `face-pan-2s.mkv` shows a head that
 * moves from x 10 to x 220 (of 320, its left edge) over 2 s.
 */
import { FLICKS_PER_SECOND } from "../src/api.ts";
import { expect, test } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import {
  appendToTimeline,
  clickClip,
  importMedia,
  mainTrack,
  menu,
  newProject,
  waitForSnapshot,
} from "../src/ui.ts";

type Snapshot = Awaited<ReturnType<typeof newProject>>;
type Position = {
  value: { x: number };
  keyframes?: { time: number; value: { x: number } }[];
};
const visual = (s: Snapshot) => mainTrack(s).clips[0]!.visual!;

test("a wide clip follows the face in an upright canvas, undone in one step", async ({
  page,
}) => {
  test.setTimeout(150_000);
  await newProject(page);
  const file = fixture("face-pan-2s.mkv");
  await importMedia(page, [file]);
  const added = await appendToTimeline(page, file);
  await menu(page, "file", "project-settings");
  await page.getByTestId("project-settings-preset").selectOption("shorts");
  await page.getByTestId("project-settings-apply").click();
  await waitForSnapshot(
    page,
    (s) => s.project.settings.height > s.project.settings.width,
    "upright canvas",
  );
  // The backdrop takes mouse clicks until the closing dialog has faded out.
  await expect(
    page.locator("[data-slot=dialog-overlay], [data-slot=dialog-content]"),
  ).toHaveCount(0);

  await clickClip(page, mainTrack(added).clips[0]!.id);
  await page.getByTestId("reframe-button").click();
  const framed = await waitForSnapshot(
    page,
    (s) => visual(s).fit === "fill",
    "the clip is reframed",
    90_000,
  );
  const keys = (visual(framed).position as Position).keyframes ?? [];
  expect(keys.length).toBeGreaterThanOrEqual(2);
  const { width, height } = framed.project.settings;
  // The picture fills the height; the head's centre in canvas widths from the middle of the canvas.
  const wide = (height * 16) / 9 / width;
  for (const { time, value } of keys) {
    const head = (55 + 105 * (time / FLICKS_PER_SECOND)) / 320 - 0.5;
    expect(
      Math.abs(head * wide + value.x),
      `the head at ${time / FLICKS_PER_SECOND} s`,
    ).toBeLessThan(0.45);
  }

  await page.getByTestId("action-undo").click();
  await waitForSnapshot(
    page,
    (s) => visual(s).fit !== "fill",
    "one undo brings the framing back",
  );
});
