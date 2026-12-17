/**
 * Object tracking (F3.38, F3.39, design `region-tracking.md`): "Track object" in the inspector,
 * a box dragged around the object on the preview, a background job that stores the tracked
 * object; then a title follows it and a blur covers it, each one undo step.
 *
 * The first test uses the committed `face-pan-2s.mkv` (a 90 px head panned from x 10 to x 220 of
 * 320 over 2 s). The second runs on real footage from `%CUTFRAME_TEST_MEDIA%\faces\` and skips
 * without it.
 */
import { existsSync } from "node:fs";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { FLICKS_PER_SECOND } from "../src/api.ts";
import { expect, test } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import {
  allClips,
  appendToTimeline,
  clickClip,
  clickRuler,
  clipBox,
  drag,
  importMedia,
  mainTrack,
  newProject,
  waitForSnapshot,
} from "../src/ui.ts";

type Snapshot = Awaited<ReturnType<typeof newProject>>;
type Keyframes = { time: number; value: unknown }[];

const regions = (s: Snapshot) => s.project.trackedRegions ?? [];
const video = (s: Snapshot) => mainTrack(s).clips[0]!;
const title = (s: Snapshot) => allClips(s).find((c) => c.source.kind === "text");
const positionKeys = (s: Snapshot): Keyframes =>
  ((title(s)?.visual?.position as { keyframes?: Keyframes } | undefined)?.keyframes ?? []);
const blurs = (s: Snapshot) => (video(s).effects ?? []).filter((e) => e.effect.id === "privacy-blur");
const x = (v: unknown) => (v as { x: number }).x;

/**
 * Drags a box from source UV (u0, v0) to (u1, v1) of the armed clip over the preview, through the
 * source-UV mapping the engine publishes for it (CDP mouse events, like `16-chroma-key-pick`).
 */
async function drawBox(page: Page, clip: string, u0: number, v0: number, u1: number, v1: number) {
  await expect
    .poll(() => page.evaluate((id) => window.__cutframeE2E!.preview().region?.clip === id, clip), {
      message: "the engine publishes the clip's source mapping",
    })
    .toBe(true);
  const { dpr, region } = await page.evaluate(() => window.__cutframeE2E!.preview());
  const picture = await page.getByTestId("preview-area").locator("> div.relative").boundingBox();
  if (!picture || !region) throw new Error("no preview picture");
  const at = (u: number, v: number) => ({
    x: picture.x + (region.origin.x + u * region.u.x + v * region.v.x) / dpr,
    y: picture.y + (region.origin.y + u * region.u.y + v * region.v.y) / dpr,
  });
  await drag(page, at(u0, v0), at(u1, v1));
}

/** Selects the main clip at `time`, arms "Track object" and draws the box; returns the stored region. */
async function trackObject(
  page: Page,
  time: number,
  uv: [number, number, number, number],
  timeout: number,
): Promise<Snapshot> {
  const before = await waitForSnapshot(page, () => true);
  // Near the clip's left end: a long clip's centre can be outside the visible timeline.
  const box = await clipBox(page, video(before).id);
  await page.mouse.click(box.x + 30, box.centerY);
  await clickRuler(page, time);
  await expect(page.getByTestId("tracked-objects-section")).toBeVisible();
  await page.getByTestId("track-object-button").click();
  await expect(page.getByTestId("track-object-hint")).toBeVisible();
  await drawBox(page, video(before).id, ...uv);
  return waitForSnapshot(page, (s) => regions(s).length > regions(before).length, "object tracked", timeout);
}

test("a tracked object is followed by a title and blurred, each undone in one step", async ({ page }) => {
  test.setTimeout(180_000);
  await newProject(page);
  const file = fixture("face-pan-2s.mkv");
  await importMedia(page, [file]);
  await appendToTimeline(page, file);

  // A title over the whole video: added at the playhead (0), on a text track.
  await page.getByTestId("action-add-text").click();
  await expect(page.getByTestId("text-edit-dock-input")).toBeFocused();
  await page.keyboard.press("Control+Enter");
  await expect(page.getByTestId("text-edit-dock")).toBeHidden();
  await waitForSnapshot(page, (s) => title(s) !== undefined, "title added");

  // At 1.0 s the head spans x 115..205, y 45..135 of 320 x 180: a box just inside it.
  const tracked = await trackObject(page, FLICKS_PER_SECOND, [0.38, 0.28, 0.62, 0.72], 90_000);
  const [region] = regions(tracked);
  // Tracked both ways over (almost) the whole 2 s clip.
  expect(region!.end - region!.start).toBeGreaterThan(1.5 * FLICKS_PER_SECOND);
  const row = page.getByTestId(`tracked-object-row-${region!.id}`);
  await expect(row).toBeVisible();
  // English or Polish, as the PC's locale picks.
  await expect(row.getByTestId("tracked-object-name")).toHaveText(/^(Object|Obiekt) 1$/);
  await expect(page.getByTestId("track-object-progress")).toHaveCount(0);

  // (b) The title follows the head: its position keys move right with the pan (210 of 320 px).
  await clickClip(page, title(tracked)!.id);
  await expect(page.getByTestId("follow-object-select")).toBeVisible();
  await page.getByTestId("follow-object-apply").click();
  const followed = await waitForSnapshot(page, (s) => positionKeys(s).length >= 2, "title keyed to the object");
  const keys = positionKeys(followed);
  expect(x(keys.at(-1)!.value) - x(keys[0]!.value)).toBeGreaterThan(0.4);
  await page.getByTestId("action-undo").click();
  await waitForSnapshot(page, (s) => positionKeys(s).length === 0, "one undo removes the follow keys");

  // (a) Blur the object: a privacy blur whose centre is keyed along the pan.
  await clickClip(page, video(followed).id);
  await row.getByTestId("tracked-object-blur").click();
  const blurred = await waitForSnapshot(page, (s) => blurs(s).length === 1, "object blurred");
  const centre = blurs(blurred)[0]!.params.center?.keyframes ?? [];
  expect(centre.length).toBeGreaterThanOrEqual(2);
  expect(x(centre.at(-1)!.value)).toBeGreaterThan(x(centre[0]!.value) + 0.3);
  await page.getByTestId("action-undo").click();
  await waitForSnapshot(page, (s) => blurs(s).length === 0, "one undo removes the blur");

  // Delete the object: the row goes, the clip keeps nothing.
  await row.getByTestId("tracked-object-delete").click();
  await waitForSnapshot(page, (s) => regions(s).length === 0, "object deleted");
  await expect(row).toHaveCount(0);
});

test("an object is tracked through real footage of people walking", async ({ page }) => {
  test.setTimeout(300_000);
  const dir = process.env.CUTFRAME_TEST_MEDIA;
  const clip = dir ? join(dir, "faces", "315-720.mp4") : "";
  test.skip(
    !dir || !existsSync(clip),
    "CUTFRAME_TEST_MEDIA has no faces\\315-720.mp4 (Mixkit clip, see its README)",
  );

  await newProject(page);
  await importMedia(page, [clip]);
  await appendToTimeline(page, clip);
  // At 3.0 s the man's shirt collar and lapels are at about u 0.55..0.68, v 0.48..0.8.
  const tracked = await trackObject(page, 3 * FLICKS_PER_SECOND, [0.56, 0.5, 0.67, 0.78], 240_000);
  const [region] = regions(tracked);
  const duration = video(tracked).duration;
  test.info().annotations.push({
    type: "span",
    description: `${region!.start / FLICKS_PER_SECOND} s .. ${region!.end / FLICKS_PER_SECOND} s of ${duration / FLICKS_PER_SECOND} s`,
  });
  expect(region!.end - region!.start, "the stored span covers most of the clip").toBeGreaterThan(
    duration * 0.7,
  );
});
