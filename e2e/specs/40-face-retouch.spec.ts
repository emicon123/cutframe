/**
 * Face retouch and body reshape (F4.07, F4.08, design `face-retouch.md`) on a drawn face, with the
 * real face model: skin and lips change, undo brings the picture back, an export waits for the faces,
 * and the box around the body is moved on the preview.
 */
import type { Page } from "@playwright/test";

import { expect, test, workDir } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import {
  expectFramesMatch,
  type Frame,
  meanColor,
  savePreview,
  settledPreview,
} from "../src/preview.ts";
import {
  appendToTimeline,
  clickClip,
  drag,
  exportDone,
  importMedia,
  mainTrack,
  newProject,
  sourceMapping,
  waitForSnapshot,
} from "../src/ui.ts";

type Snapshot = Awaited<ReturnType<typeof newProject>>;

const effect = (s: Snapshot, id: string) =>
  mainTrack(s).clips[0]!.effects?.find((each) => each.effect.id === id);

/** `drawn-face.png` (square, so in the middle of the 16:9 canvas), selected. */
async function face(page: Page): Promise<string> {
  await newProject(page);
  const file = fixture("drawn-face.png");
  await importMedia(page, [file]);
  const clip = mainTrack(await appendToTimeline(page, file)).clips[0]!.id;
  await clickClip(page, clip);
  return clip;
}

const facesFound = (page: Page) =>
  expect(page.getByTestId("retouch-state")).toHaveAttribute(
    "data-state",
    "ready",
    { timeout: 60_000 },
  );

/** From a share of the picture's width to one of the canvas. */
const across = (x: number) => 0.5 + (x - 0.5) * (9 / 16);
/** The upper lip and the wall beside the head. */
const lips = (f: Frame) =>
  meanColor(f, across(0.46), 0.722, across(0.54), 0.735);
const wall = (f: Frame) => meanColor(f, across(0.02), 0.2, across(0.12), 0.8);

test("makeup and smooth skin change the face only, and undo takes them back", async ({
  page,
}, testInfo) => {
  test.setTimeout(180_000);
  await face(page);
  const plain = await settledPreview(page);

  await page.getByTestId("retouch-makeup").click();
  await waitForSnapshot(
    page,
    (s) => effect(s, "makeup")?.enabled === true,
    "makeup added",
  );
  await facesFound(page);
  await page.getByTestId("retouch-makeup-preset-classic").click();
  await waitForSnapshot(
    page,
    (s) => Number(effect(s, "makeup")?.params?.liner?.value) > 0.7,
    "preset applied",
  );
  const green = (frame: Frame) => lips(frame).g;
  await expect
    .poll(async () => green(await settledPreview(page)))
    .toBeLessThan(green(plain) - 15);
  const madeUp = await settledPreview(page);
  await savePreview(testInfo, "makeup-classic", madeUp);
  expect(Math.abs(wall(madeUp).g - wall(plain).g)).toBeLessThan(2);

  await page.getByTestId("action-undo").click();
  await page.getByTestId("action-undo").click();
  await waitForSnapshot(
    page,
    (s) => effect(s, "makeup") === undefined,
    "makeup undone",
  );
  expectFramesMatch(plain, await settledPreview(page));

  // The faces are there already, for every effect.
  await page.getByTestId("retouch-face-reshape").click();
  await waitForSnapshot(
    page,
    (s) => effect(s, "face-reshape") !== undefined,
    "face shape added",
  );
  await facesFound(page);
  await savePreview(testInfo, "face-shape", await settledPreview(page));

  await page.getByTestId("action-export").click();
  await page.getByTestId("export-target-video").click();
  await page.getByTestId("export-file-name").fill("e2e-retouch");
  await page.getByTestId("export-folder").fill(workDir());
  await page.getByTestId("export-start").click();
  await expect(exportDone(page, "e2e-retouch")).toBeVisible({
    timeout: 90_000,
  });
});

test("the box around the body is dragged on the preview", async ({
  page,
}, testInfo) => {
  test.setTimeout(120_000);
  const clip = await face(page);
  await page.getByTestId("retouch-body-reshape").click();
  await waitForSnapshot(
    page,
    (s) => effect(s, "body-reshape") !== undefined,
    "body shape added",
  );
  await settledPreview(page);
  const at = await sourceMapping(page, clip, "mask");
  await drag(page, at(0.5, 0.5), at(0.6, 0.45));
  const moved = await waitForSnapshot(
    page,
    (s) =>
      ((effect(s, "body-reshape")?.params?.center?.value as { x?: number })
        ?.x ?? 0) > 0.55,
    "box moved",
  );
  const center = effect(moved, "body-reshape")!.params!.center!.value as {
    x: number;
    y: number;
  };
  expect(center.x).toBeCloseTo(0.6, 1);
  expect(center.y).toBeCloseTo(0.45, 1);
  await savePreview(testInfo, "body-shape", await settledPreview(page));
});
