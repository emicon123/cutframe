/**
 * Frame effects (F3.35-F3.37, F3.42, design `retime-image-processing.md`): smooth slow motion, frame
 * blending, motion blur and noise reduction from the inspector to the picture. In the committed
 * `moving-disc.mkv` a bright disc crosses the picture.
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
type Effects = { interpolation: string; motionBlur: number; denoise: number };
const effects = (s: Snapshot) =>
  (mainTrack(s).clips[0]!.visual?.frameFx as Effects | undefined) ?? null;

/** At half speed a source frame lasts two project frames: the second one of a pair. */
async function between(page: Page): Promise<Frame> {
  await clickRuler(page, (FLICKS_PER_SECOND * 11) / 30);
  return settledPreview(page);
}

async function type(page: Page, field: string, percent: string) {
  await page.getByTestId(field).fill(percent);
  await page.getByTestId(field).press("Enter");
}

test("slow motion gets new frames, blur and noise reduction change the picture", async ({
  page,
}, testInfo) => {
  test.setTimeout(180_000);
  await newProject(page);
  const file = fixture("moving-disc.mkv");
  await importMedia(page, [file]);
  const added = await appendToTimeline(page, file);
  const clip = mainTrack(added).clips[0]!.id;

  await clickClip(page, clip);
  await page
    .getByRole("button", { name: /^(Set speed to|Ustaw prędkość) 0[.,]5×$/ })
    .click();
  await waitForSnapshot(
    page,
    (s) => mainTrack(s).clips[0]!.duration > FLICKS_PER_SECOND,
    "the clip plays at half speed",
  );
  const held = await between(page);

  const pictures: Record<string, Frame> = {};
  for (const choice of ["blend", "flow"] as const) {
    await clickClip(page, clip);
    await page.getByTestId(`motion-between-${choice}`).click();
    await waitForSnapshot(
      page,
      (s) => effects(s)?.interpolation === choice,
      choice,
    );
    pictures[choice] = await between(page);
    await savePreview(testInfo, choice, pictures[choice]);
    expect(psnr(held, pictures[choice])).toBeLessThan(40);
  }
  expect(psnr(pictures.blend!, pictures.flow!)).toBeLessThan(40);

  await clickClip(page, clip);
  await type(page, "motion-blur", "100");
  await waitForSnapshot(page, (s) => effects(s)?.motionBlur === 1, "blur");
  const blurred = await between(page);
  await savePreview(testInfo, "blurred", blurred);
  expect(psnr(pictures.flow!, blurred)).toBeLessThan(45);

  await clickClip(page, clip);
  await type(page, "motion-denoise", "80");
  await waitForSnapshot(
    page,
    (s) => (effects(s)?.denoise ?? 0) > 0.7,
    "noise reduction",
  );

  // All off again: the picture is as before.
  await type(page, "motion-blur", "0");
  await type(page, "motion-denoise", "0");
  await page.getByTestId("motion-between-off").click();
  await waitForSnapshot(page, (s) => effects(s) === null, "everything off");
  expectFramesMatch(held, await between(page));
});
