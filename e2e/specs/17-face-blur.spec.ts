/**
 * Face blur (F3.39, design `face-tracking.md`): "Blur faces" in the inspector analyses the clip in
 * the background and adds one keyframed `privacy-blur` per tracked face, as one undo step.
 *
 * The first test uses the committed `face-pan-2s.mkv` (a public-domain portrait panned left to
 * right). The second runs on real footage from `%CUTFRAME_TEST_MEDIA%\faces\` and skips without it.
 */
import { existsSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import {
  appendToTimeline,
  clickClip,
  importMedia,
  mainTrack,
  newProject,
  waitForSnapshot,
} from "../src/ui.ts";

type Snapshot = Awaited<ReturnType<typeof newProject>>;
const blurs = (s: Snapshot) =>
  (mainTrack(s).clips[0]?.effects ?? []).filter((e) => e.effect.id === "privacy-blur");

async function blurFacesOf(page: Parameters<typeof newProject>[0], file: string, timeout: number) {
  await newProject(page);
  await importMedia(page, [file]);
  const added = await appendToTimeline(page, file);
  await clickClip(page, mainTrack(added).clips[0]!.id);
  await expect(page.getByTestId("face-blur-row")).toBeVisible();
  await page.getByTestId("face-blur-button").click();
  return waitForSnapshot(page, (s) => blurs(s).length > 0, "face blurs added", timeout);
}

test("blur faces adds a blur that follows the panned face, undone in one step", async ({ page }) => {
  test.setTimeout(120_000);
  const done = await blurFacesOf(page, fixture("face-pan-2s.mkv"), 60_000);

  const [blur] = blurs(done);
  expect(blurs(done)).toHaveLength(1);
  const centre = blur!.params.center?.keyframes ?? [];
  expect(centre.length).toBeGreaterThanOrEqual(2);
  const x = (v: unknown) => (v as { x: number }).x;
  // The portrait pans left to right, so the blur's centre does too.
  expect(x(centre.at(-1)!.value)).toBeGreaterThan(x(centre[0]!.value) + 0.3);
  await expect(page.getByTestId("face-blur-progress")).toHaveCount(0);

  await page.getByTestId("action-undo").click();
  await waitForSnapshot(page, (s) => blurs(s).length === 0, "one undo removes the face blur");
});

test("blur faces tracks the face in real portrait footage", async ({ page }) => {
  test.setTimeout(300_000);
  const dir = process.env.CUTFRAME_TEST_MEDIA;
  const clip = dir ? join(dir, "faces", "42323-1080.mp4") : "";
  test.skip(
    !dir || !existsSync(clip),
    "CUTFRAME_TEST_MEDIA has no faces\\42323-1080.mp4 (Mixkit clip, see its README)",
  );

  const done = await blurFacesOf(page, clip, 240_000);
  // One person talking to the camera: her blur is keyed across the whole clip.
  const duration = mainTrack(done).clips[0]!.duration;
  const spans = blurs(done).map((b) => {
    const keys = b.params.center?.keyframes ?? [];
    return keys.length ? keys.at(-1)!.time - keys[0]!.time : 0;
  });
  expect(Math.max(...spans)).toBeGreaterThan(duration * 0.8);
});
