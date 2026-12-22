/**
 * Scenario 6 (design `e2e-testing.md` §5): playback starts and stops with Space and the playhead
 * advances in between. Smoothness on the real display is on the computer-use checklist
 * (docs/testing-e2e.md), not here.
 */
import { FLICKS_PER_SECOND } from "../src/api.ts";
import { expect, test } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import {
  appendToTimeline,
  importMedia,
  menu,
  newProject,
  playhead,
  waitForSnapshot,
} from "../src/ui.ts";

test("Space starts and stops playback and the playhead advances", async ({ page }) => {
  await newProject(page);
  const file = fixture("numbered-gop.mp4"); // 2 s
  await importMedia(page, [file]);
  await appendToTimeline(page, file);
  await appendToTimeline(page, file);
  // Keyboard focus on the timeline, where Space is the transport key.
  await page.getByTestId("timeline-canvas").focus();
  expect(await playhead(page)).toMatchObject({ state: "paused", time: 0 });

  await page.keyboard.press("Space");
  await expect.poll(async () => (await playhead(page)).state).toBe("playing");
  const started = Date.now();
  await expect
    .poll(async () => (await playhead(page)).time, { timeout: 5000 })
    .toBeGreaterThan(FLICKS_PER_SECOND / 2);

  await page.keyboard.press("Space");
  await expect.poll(async () => (await playhead(page)).state).toBe("paused");
  const stopped = await playhead(page);
  const elapsed = (Date.now() - started) / 1000;
  // Real time, give or take: it neither ran ahead nor stalled.
  expect(stopped.time / FLICKS_PER_SECOND).toBeGreaterThan(0.4);
  expect(stopped.time / FLICKS_PER_SECOND).toBeLessThan(elapsed + 0.5);

  await page.waitForTimeout(500);
  expect((await playhead(page)).time, "paused means the playhead stays").toBe(stopped.time);
});

test("the master popover turns the limiter off and on as undoable edits", async ({ page }) => {
  const fresh = await newProject(page);
  expect(fresh.project.masterLimiter, "on by default").toBe(true);
  // Before any audio has played the loudness readout has no value.
  await expect(page.getByTestId("loudness-button")).toHaveText("— LUFS");

  await page.getByTestId("master-volume").click();
  const limiter = page.getByTestId("master-volume-popover").getByTestId("master-limiter");
  await expect(limiter).toBeChecked();
  // A plain click: the box follows Rust's answer, and `uncheck()` fails unless it flips at once.
  await limiter.click();
  await waitForSnapshot(page, (s) => !s.project.masterLimiter, "the limiter off");
  await expect(limiter).not.toBeChecked();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("master-volume-popover")).toHaveCount(0);

  // Edit → Undo: the popover hands focus back to its trigger, so a shortcut would race it.
  await menu(page, "edit", "undo");
  await waitForSnapshot(page, (s) => s.project.masterLimiter, "the limiter back on");
});
