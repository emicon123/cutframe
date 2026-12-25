/**
 * Stabilisation (F3.34, design `motion-analysis.md`): a level in the inspector measures the camera's
 * motion in the background and steadies the picture; another level and "Off" need no analysis. The
 * committed `shaky.mkv` is a still pattern whose picture jumps from frame to frame.
 */
import type { Page } from "@playwright/test";

import { FLICKS_PER_SECOND } from "../src/api.ts";
import { expect, test } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import {
  expectFramesMatch,
  type Frame,
  psnr,
  savePreview,
  settledPreview,
} from "../src/preview.ts";
import {
  appendToTimeline,
  clickClip,
  clickRuler,
  importMedia,
  mainTrack,
  newProject,
  waitForSnapshot,
} from "../src/ui.ts";

type Snapshot = Awaited<ReturnType<typeof newProject>>;
const steady = (s: Snapshot) =>
  (mainTrack(s).clips[0]!.visual?.stabilize as
    { level: string; zoom: number } | null | undefined) ?? null;

/** The picture at 1 s, at 1.5 s and at 2 s: the same pattern, unless the camera moved. */
async function looks(page: Page): Promise<Frame[]> {
  const frames = [];
  for (const half of [2, 3, 4]) {
    await clickRuler(page, (half * FLICKS_PER_SECOND) / 2);
    frames.push(await settledPreview(page));
  }
  return frames;
}

/** How much alike the pictures are, dB. */
const alike = ([a, b, c]: Frame[]) => (psnr(a!, b!) + psnr(b!, c!)) / 2;

test("a shaky clip becomes steady, and is as before when turned off", async ({
  page,
}, testInfo) => {
  test.setTimeout(180_000);
  await newProject(page);
  const file = fixture("shaky.mkv");
  await importMedia(page, [file]);
  const added = await appendToTimeline(page, file);
  const clip = mainTrack(added).clips[0]!.id;
  const before = await looks(page);

  await clickClip(page, clip);
  await page.getByTestId("stabilize-strong").click();
  const done = await waitForSnapshot(
    page,
    (s) => steady(s) !== null,
    "the clip is stabilised",
    90_000,
  );
  expect(steady(done)!.level).toBe("strong");
  expect(steady(done)!.zoom).toBeGreaterThan(1.03);
  const after = await looks(page);
  await savePreview(testInfo, "stabilised", after[0]!);
  expect(alike(after)).toBeGreaterThan(alike(before) + 3);

  // The motion is known now: these are plain edits.
  await clickClip(page, clip);
  await page.getByTestId("stabilize-light").click();
  await waitForSnapshot(
    page,
    (s) => steady(s)?.level === "light",
    "another level",
  );
  await page.getByTestId("stabilize-off").click();
  await waitForSnapshot(page, (s) => steady(s) === null, "stabilisation off");
  const off = await looks(page);
  for (const [i, frame] of off.entries()) expectFramesMatch(before[i]!, frame);
});
