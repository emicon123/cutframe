/**
 * HSL and curves (F3.25, F3.26, design `curves-hsl.md`): a hue slider and a dragged curve point
 * change the previewed picture, a drag is one undo step, and reset stores no curve.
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
import type { ProjectSnapshot } from "../src/api.ts";

/** The mean of one channel (0 = red) over the frame. */
function mean(frame: Frame, channel: number): number {
  let sum = 0;
  for (let i = channel; i < frame.rgba.length; i += 4)
    sum += frame.rgba[i] ?? 0;
  return sum / (frame.rgba.length / 4);
}

/** The mean absolute difference of two frames of one size. */
function difference(a: Frame, b: Frame): number {
  let sum = 0;
  for (let i = 0; i < a.rgba.length; i++)
    sum += Math.abs((a.rgba[i] ?? 0) - (b.rgba[i] ?? 0));
  return sum / a.rgba.length;
}

const param = (s: ProjectSnapshot, id: string): unknown =>
  mainTrack(s).clips[0]?.effects?.find((e) => e.effect.id === "adjust")?.params[
    id
  ]?.value;

test("an HSL slider and a curve change the picture", async ({
  page,
}, testInfo) => {
  await newProject(page);
  const file = fixture("h264-aac.mp4"); // colourful testsrc2
  await importMedia(page, [file]);
  const added = await appendToTimeline(page, file);
  const clip = mainTrack(added).clips[0]!;
  const before = await readDrawnPreview(page);
  await clickClip(page, clip.id);

  // F3.25: greens without colour.
  await page.getByTestId("inspector-adjust-group-hsl").click();
  await page.getByTestId("inspector-adjust-hsl-Green").click();
  const saturation = page.getByTestId("inspector-adjust-hslGreenSat");
  await saturation.fill("-100");
  await saturation.press("Enter");
  await waitForSnapshot(
    page,
    (s) => param(s, "hslGreenSat") === -1,
    "greens set",
  );
  await expect
    .poll(async () => difference(before, await readPreview(page)))
    .toBeGreaterThan(2);
  const grey = await readPreview(page);
  await savePreview(testInfo, "25-hsl", grey);

  // F3.26: the black point of the red curve dragged up, in one undo step.
  await page.getByTestId("inspector-adjust-group-curves").click();
  await page.getByTestId("inspector-adjust-curve-curveRed").click();
  const editor = page.getByTestId("adjust-curve-editor");
  // Centred, not only "if needed": a half-visible graph counts as visible, and the black point sits
  // at its bottom, outside the panel.
  await editor.evaluate((e) => e.scrollIntoView({ block: "center" }));
  const point = (await page.getByTestId("adjust-curve-point-0").boundingBox())!;
  const graph = (await editor.boundingBox())!;
  const from = { x: point.x + point.width / 2, y: point.y + point.height / 2 };
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move(from.x, from.y - graph.height / 4, { steps: 4 });
  await page.mouse.move(from.x, from.y - graph.height / 2, { steps: 4 });
  await page.mouse.up();
  await waitForSnapshot(
    page,
    (s) => {
      const curve = param(s, "curveRed") as
        { x: number; y: number }[] | undefined;
      return curve?.length === 2 && Math.abs(curve[0]!.y - 0.5) < 0.05;
    },
    "red curve lifted",
  );
  await expect
    .poll(async () => mean(await readPreview(page), 0) - mean(grey, 0))
    .toBeGreaterThan(20);
  await savePreview(testInfo, "25-red-curve", await readPreview(page));

  await page.getByTestId("action-undo").click();
  await waitForSnapshot(
    page,
    (s) => param(s, "curveRed") === undefined && param(s, "hslGreenSat") === -1,
    "the whole drag undone",
  );
  await page.getByTestId("action-redo").click();
  await waitForSnapshot(
    page,
    (s) => param(s, "curveRed") !== undefined,
    "the drag redone",
  );
  await page.getByTestId("inspector-adjust-curve-reset").click();
  await waitForSnapshot(
    page,
    (s) => param(s, "curveRed") === undefined,
    "the curve reset",
  );
});
