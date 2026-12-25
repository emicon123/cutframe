/**
 * Blurring chosen faces only (F3.39, task 0775, design `region-tracking.md` §14): "Find faces"
 * lists the faces and blurs nothing; a ticked face, in the list or by its box on the preview, is
 * blurred alone. The clip is a photo of three people (public domain, see its README).
 */
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { expect, test } from "../src/fixtures.ts";
import { ROOT } from "../src/paths.ts";
import { type Frame, readPreview, savePreview, settledPreview } from "../src/preview.ts";
import {
  appendToTimeline,
  clickClip,
  importMedia,
  mainTrack,
  newProject,
  waitForSnapshot,
} from "../src/ui.ts";

type Snapshot = Awaited<ReturnType<typeof newProject>>;
type Point = { x: number; y: number };

const faces = (s: Snapshot) => (s.project.trackedRegions ?? []).filter((r) => r.kind === "face");
const blurs = (s: Snapshot) =>
  (mainTrack(s).clips[0]?.effects ?? []).filter((e) => e.effect.id === "privacy-blur");

/** Mean absolute difference of two frames in the middle half of a face box (canvas fractions). */
function change(a: Frame, b: Frame, corners: readonly Point[]): number {
  const xs = corners.map((c) => c.x);
  const ys = corners.map((c) => c.y);
  const [left, right] = [Math.min(...xs), Math.max(...xs)];
  const [top, bottom] = [Math.min(...ys), Math.max(...ys)];
  let sum = 0;
  let count = 0;
  for (let y = 0; y < a.height; y++) {
    for (let x = 0; x < a.width; x++) {
      const u = ((x + 0.5) / a.width - left) / (right - left);
      const v = ((y + 0.5) / a.height - top) / (bottom - top);
      if (u < 0.25 || u > 0.75 || v < 0.25 || v > 0.75) continue;
      for (let c = 0; c < 3; c++) {
        const i = (y * a.width + x) * 4 + c;
        sum += Math.abs((a.rgba[i] ?? 0) - (b.rgba[i] ?? 0));
        count++;
      }
    }
  }
  return count === 0 ? 0 : sum / count;
}

/** The drawn face boxes, once the engine has published `count` of them. */
async function faceBoxes(page: Page, count: number) {
  await expect
    .poll(() => page.evaluate(() => window.__cutframeE2E!.preview().faces.length))
    .toBe(count);
  return page.evaluate(() => window.__cutframeE2E!.preview());
}

test("only the chosen face is blurred", async ({ page }, testInfo) => {
  test.setTimeout(120_000);
  const photo = join(ROOT, "crates", "vision", "tests", "fixtures", "faces-pd.jpg");
  await newProject(page);
  await importMedia(page, [photo]);
  const added = await appendToTimeline(page, photo);
  await clickClip(page, mainTrack(added).clips[0]!.id);
  const before = await settledPreview(page);

  await page.getByTestId("find-faces-button").click();
  const found = await waitForSnapshot(page, (s) => faces(s).length > 0, "faces found", 60_000);
  expect(faces(found)).toHaveLength(3);
  expect(blurs(found), "finding blurs nothing").toHaveLength(0);
  await expect(page.getByTestId("face-list")).toBeVisible();
  await expect(page.getByTestId("face-list-blur")).toBeDisabled();

  // Ticked by its box on the preview; the list shows it.
  const { dpr, canvasRect, faces: boxes } = await faceBoxes(page, 3);
  const chosen = boxes[1]!;
  const picture = await page.getByTestId("preview-area").locator("> div.relative").boundingBox();
  if (!picture || !canvasRect) throw new Error("no preview picture");
  const middle = (axis: "x" | "y") => chosen.corners.reduce((sum, c) => sum + c[axis], 0) / 4 / dpr;
  await page.mouse.click(picture.x + middle("x"), picture.y + middle("y"));
  await expect(page.getByTestId(`face-row-${chosen.region}`)).toHaveAttribute("data-chosen", "true");

  await page.getByTestId("face-list-blur").click();
  const blurred = await waitForSnapshot(page, (s) => blurs(s).length > 0, "the chosen face blurred");
  expect(blurs(blurred)).toHaveLength(1);
  await expect(
    page.getByTestId(`face-row-${chosen.region}`).getByTestId("face-row-blurred"),
  ).toBeVisible();

  const inCanvas = (corners: readonly Point[]) =>
    corners.map((c) => ({
      x: (c.x - canvasRect.x) / canvasRect.width,
      y: (c.y - canvasRect.y) / canvasRect.height,
    }));
  await expect
    .poll(async () => change(before, await readPreview(page), inCanvas(chosen.corners)))
    .toBeGreaterThan(3);
  const after = await readPreview(page);
  await savePreview(testInfo, "26-one-face-blurred", after);
  for (const other of boxes.filter((box) => box.region !== chosen.region)) {
    expect(change(before, after, inCanvas(other.corners)), "the others stay").toBeLessThan(1);
  }

  await page.getByTestId("action-undo").click();
  const undone = await waitForSnapshot(page, (s) => blurs(s).length === 0, "one undo removes the blur");
  expect(faces(undone), "the faces stay to choose from").toHaveLength(3);
});
