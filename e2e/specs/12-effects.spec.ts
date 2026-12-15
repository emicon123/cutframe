/**
 * Task 0570 (design `effects.md` §2, e2e): the inspector's Effects section adds a `border` to the
 * clip's stack (the preview's edge turns white), a second effect moves above it, the eye turns
 * the border off and the remove button takes it away.
 */
import { expect, test } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import { type Frame, readDrawnPreview, readPreview, savePreview } from "../src/preview.ts";
import {
  appendToTimeline,
  clickClip,
  importMedia,
  mainTrack,
  newProject,
  waitForSnapshot,
} from "../src/ui.ts";

/** Darkest channel of the pixel at fractions `(fx, fy)` of the frame: near 255 only for white. */
function whiteness(frame: Frame, fx: number, fy: number): number {
  const x = Math.min(frame.width - 1, Math.floor(fx * frame.width));
  const y = Math.min(frame.height - 1, Math.floor(fy * frame.height));
  const i = (y * frame.width + x) * 4;
  return Math.min(
    frame.rgba[i] ?? 0,
    frame.rgba[i + 1] ?? 0,
    frame.rgba[i + 2] ?? 0,
  );
}

const stack = (s: Parameters<typeof mainTrack>[0]) =>
  (mainTrack(s).clips[0]?.effects ?? []).map((e) => ({
    id: e.effect.id,
    enabled: e.enabled !== false,
  }));

test("effects stack on a clip, reorder, turn off and go away", async ({
  page,
}, testInfo) => {
  await newProject(page);
  const file = fixture("h264-aac.mp4");
  await importMedia(page, [file]);
  const added = await appendToTimeline(page, file);
  const clip = mainTrack(added).clips[0]!;
  // The top edge in the middle is on the clip even when the preview pillarboxes it.
  const corner = (frame: Frame) => whiteness(frame, 0.5, 0.005);
  const plain = corner(await readDrawnPreview(page));
  expect(plain, "no border yet").toBeLessThan(200);

  await clickClip(page, clip.id);
  await expect(page.getByTestId("inspector-effects-empty")).toBeVisible();
  await page.getByTestId("inspector-effects-add").selectOption("border");
  await waitForSnapshot(
    page,
    (s) => stack(s).some((e) => e.id === "border"),
    "border added",
  );
  await expect
    .poll(async () => corner(await readPreview(page)))
    // White, give or take the preview's scaling and colour conversion.
    .toBeGreaterThan(Math.max(205, plain + 40));
  await savePreview(testInfo, "12-border", await readPreview(page));

  // A second effect goes to the end of the stack, then moves above the border.
  await page.getByTestId("inspector-effects-add").selectOption("mirror");
  await waitForSnapshot(
    page,
    (s) =>
      stack(s)
        .map((e) => e.id)
        .join() === "border,mirror",
    "mirror added",
  );
  await page.getByTestId("inspector-effect-1-up").click();
  await waitForSnapshot(
    page,
    (s) =>
      stack(s)
        .map((e) => e.id)
        .join() === "mirror,border",
    "mirror moved up",
  );

  // The eye turns the border off; the preview loses it.
  await page.getByTestId("inspector-effect-1-enabled").click();
  await waitForSnapshot(
    page,
    (s) => stack(s)[1]?.enabled === false,
    "border off",
  );
  await expect
    .poll(async () => corner(await readPreview(page)))
    // Mirror stays on, so the pixel is the mirrored picture: no longer white.
    .toBeLessThan(180);

  await page.getByTestId("inspector-effect-1-remove").click();
  await waitForSnapshot(
    page,
    (s) =>
      stack(s)
        .map((e) => e.id)
        .join() === "mirror",
    "border removed",
  );
});
