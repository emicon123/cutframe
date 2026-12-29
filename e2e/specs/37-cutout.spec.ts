/**
 * Cutouts (F4.01, F4.02, design `local-cutout.md`): the background removed, a tracked object cut out and
 * corrected with the brush, an export that waits for the cutout, and an effect drawn around it. The e2e
 * build has made-up models (`src-tauri/src/cutout/fake.rs`): people are an ellipse in the middle of
 * the picture, an object fills its box with one. They are always "downloaded", so the question before a
 * download does not come up here; `cutoutActions.test.tsx` covers it.
 */
import { existsSync } from "node:fs";
import { join } from "node:path";

import type { Page } from "@playwright/test";

import { FLICKS_PER_SECOND } from "../src/api.ts";
import { expect, test, workDir } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import { expectFramesMatch, type Frame, meanColor, savePreview, settledPreview } from "../src/preview.ts";
import {
  appendToTimeline,
  clickClip,
  clickRuler,
  drag,
  exportDone,
  importMedia,
  mainTrack,
  newProject,
  sourceMapping,
  waitForSnapshot,
} from "../src/ui.ts";

/** The folder with the real models; the app then has no made-up ones. */
const REAL_MODELS = process.env.CUTFRAME_E2E_CUTOUT_MODELS;

type Snapshot = Awaited<ReturnType<typeof newProject>>;
type Subject = { kind: string; region?: string; marks?: { keep: boolean }[] };

const effect = (s: Snapshot, id: string) =>
  mainTrack(s).clips[0]!.effects?.find((each) => each.effect.id === id);
/** Left out of the project while it is the default, people. */
const subject = (s: Snapshot) => mainTrack(s).clips[0]!.visual?.cutout as Subject | undefined;

/** The panned portrait on a plain blue background, selected, with the playhead at 1 s. */
async function portrait(page: Page): Promise<string> {
  await newProject(page);
  const file = fixture("face-pan-2s.mkv");
  await importMedia(page, [file]);
  const clip = mainTrack(await appendToTimeline(page, file)).clips[0]!.id;
  await clickClip(page, clip);
  await clickRuler(page, FLICKS_PER_SECOND);
  return clip;
}

const cutoutState = (page: Page, state: string) =>
  expect(page.getByTestId("cutout-state")).toHaveAttribute("data-state", state, { timeout: 60_000 });

/** The brightest channel of the background left of the middle: 0 where the canvas shows through. */
const background = (frame: Frame) => {
  const { r, g, b } = meanColor(frame, 0.05, 0.3, 0.2, 0.7);
  return Math.max(r, g, b);
};

test("the background goes away, comes back with undo, and an outline uses the same cutout", async ({
  page,
}, testInfo) => {
  test.skip(REAL_MODELS !== undefined, "needs the made-up models");
  test.setTimeout(180_000);
  await portrait(page);
  const whole = await settledPreview(page);
  expect(background(whole)).toBeGreaterThan(40);

  await page.getByTestId("cutout-enable").click();
  await waitForSnapshot(page, (s) => effect(s, "cutout")?.enabled === true, "background removal added");
  await cutoutState(page, "ready");
  await expect.poll(async () => background(await settledPreview(page))).toBeLessThan(6);
  const without = await settledPreview(page);
  await savePreview(testInfo, "background-removed", without);

  // Turning it on is one step, and what is prepared stays prepared.
  await page.getByTestId("action-undo").click();
  await waitForSnapshot(page, (s) => effect(s, "cutout") === undefined, "removal undone");
  expectFramesMatch(whole, await settledPreview(page));
  await page.getByTestId("action-redo").click();
  await waitForSnapshot(page, (s) => effect(s, "cutout") !== undefined, "removal done again");
  await cutoutState(page, "ready");
  expectFramesMatch(without, await settledPreview(page));

  await page.getByTestId("left-panel-library").filter({ visible: true }).click();
  await page.getByTestId("library-kind-effect").click();
  await page.getByTestId("library-tile-person-outline").click();
  await waitForSnapshot(page, (s) => effect(s, "person-outline") !== undefined, "outline added");
  await cutoutState(page, "ready");
  await savePreview(testInfo, "outline", await settledPreview(page));
});

test("a tracked object is cut out, corrected with the brush, and the export waits for it", async ({
  page,
}, testInfo) => {
  test.skip(REAL_MODELS !== undefined, "needs the made-up models");
  test.setTimeout(240_000);
  const clip = await portrait(page);
  // At 1.0 s the portrait spans x 115..205, y 45..135 of 320 x 180.
  await page.getByTestId("track-object-button").click();
  const box = await sourceMapping(page, clip);
  await drag(page, box(0.38, 0.28), box(0.62, 0.72));
  await waitForSnapshot(page, (s) => s.project.trackedRegions?.length === 1, "object tracked", 90_000);

  await page.getByTestId("tracked-object-cut-out").click();
  await waitForSnapshot(
    page,
    (s) => subject(s)?.kind === "object" && effect(s, "cutout") !== undefined,
    "object cut out in one step",
  );
  await expect(page.getByTestId("tracked-object-delete")).toBeDisabled();
  await expect(page.getByTestId("cutout-state")).toHaveAttribute("data-state", /ready|gaps/, {
    timeout: 60_000,
  });
  // Only the ellipse in the object's box is left, less of the picture than `settledPreview` expects.
  const object = () => settledPreview(page, 0.03);
  await expect.poll(async () => background(await object())).toBeLessThan(6);
  await savePreview(testInfo, "object", await object());

  await page.getByTestId("cutout-keep").click();
  const at = await sourceMapping(page, clip);
  await drag(page, at(0.45, 0.5), at(0.55, 0.5));
  const painted = await waitForSnapshot(page, (s) => (subject(s)?.marks?.length ?? 0) > 0, "marks added");
  expect(subject(painted)!.marks!.length).toBeLessThanOrEqual(8);
  expect(subject(painted)!.marks!.every((mark) => mark.keep)).toBe(true);
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("cutout-keep")).toHaveAttribute("aria-pressed", "false");
  // Nothing starts by itself after a stroke.
  await cutoutState(page, "missing");

  await page.getByTestId("action-export").click();
  await page.getByTestId("export-target-video").click();
  await page.getByTestId("export-file-name").fill("e2e-cutout");
  await page.getByTestId("export-folder").fill(workDir());
  await expect(page.getByTestId("export-prepare-cutouts")).toBeVisible();
  await expect(page.getByTestId("export-start")).toBeDisabled();
  await page.getByTestId("export-prepare-cutouts").click();
  await expect(page.getByTestId("export-start")).toBeEnabled({
    timeout: 60_000,
  });
  await expect(page.getByTestId("export-prepare-cutouts")).toHaveCount(0);
  await page.getByTestId("export-cancel").click();

  // One undo step for the stroke; the cutout from before it is still there.
  await page.getByTestId("action-undo").click();
  await waitForSnapshot(page, (s) => (subject(s)?.marks?.length ?? 0) === 0, "stroke undone");
  await expect(page.getByTestId("cutout-state")).toHaveAttribute("data-state", /ready|gaps/);
});

test("a real person is cut out of ten seconds of film and exported", async ({ page }, testInfo) => {
  const film = join(process.env.CUTFRAME_TEST_MEDIA ?? "", "people", "talking-1080p-ccbysa.webm");
  test.skip(!REAL_MODELS, "CUTFRAME_E2E_CUTOUT_MODELS is not set to a folder with the models");
  test.skip(!existsSync(film), "CUTFRAME_TEST_MEDIA has no people/talking-1080p-ccbysa.webm");
  test.setTimeout(600_000);
  await newProject(page);
  await importMedia(page, [film]);
  const clip = mainTrack(await appendToTimeline(page, film)).clips[0]!.id;
  // Its first ten seconds.
  await clickClip(page, clip);
  await clickRuler(page, 10 * FLICKS_PER_SECOND);
  await page.getByTestId("action-split").click();
  const split = await waitForSnapshot(page, (s) => mainTrack(s).clips.length === 2, "the film split");
  await page.keyboard.press("Escape");
  await clickClip(page, mainTrack(split).clips[1]!.id);
  await page.getByTestId("action-delete").click();
  await waitForSnapshot(page, (s) => mainTrack(s).clips.length === 1, "the rest deleted");
  await clickClip(page, clip);
  await page.getByTestId("cutout-enable").click();
  await expect(page.getByTestId("cutout-state")).toHaveAttribute("data-state", "ready", { timeout: 300_000 });
  await page.getByTestId("left-panel-library").filter({ visible: true }).click();
  await page.getByTestId("library-kind-effect").click();
  await page.getByTestId("library-tile-person-outline").click();
  for (const second of [1, 4, 8]) {
    await clickRuler(page, second * FLICKS_PER_SECOND);
    const frame = await settledPreview(page);
    await savePreview(testInfo, `real-${second}s`, frame);
    // The wall beside the person is gone, the shirt is not.
    expect(Math.max(...Object.values(meanColor(frame, 0.8, 0.98, 0.1, 0.5)))).toBeLessThan(6);
    expect(Math.max(...Object.values(meanColor(frame, 0.4, 0.5, 0.75, 0.9)))).toBeGreaterThan(40);
  }
  await page.getByTestId("action-export").click();
  await page.getByTestId("export-target-video").click();
  await page.getByTestId("export-file-name").fill("e2e-real-cutout");
  await page.getByTestId("export-folder").fill(workDir());
  await page.getByTestId("export-start").click();
  await expect(exportDone(page, "e2e-real-cutout")).toBeVisible({
    timeout: 120_000,
  });
  const path = await exportDone(page, "e2e-real-cutout").getAttribute("data-path");
  await testInfo.attach("film", { path: path! });
});
