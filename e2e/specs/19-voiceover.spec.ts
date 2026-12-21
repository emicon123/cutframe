/**
 * Voiceover recording (F2.78, design `audio-basics.md` §6.4) with the e2e build's synthetic input
 * (`CUTFRAME_E2E_SYNTHETIC_INPUT`, set by `src/app.ts`): the panel opens on the synthetic device,
 * its meter moves, a take lands on a new audio track as one undo step, Discard adds nothing, and a
 * take recorded over a paused timeline lands too.
 */
import { FLICKS_PER_SECOND } from "../src/api.ts";
import { expect, test } from "../src/fixtures.ts";
import { allClips, newProject, snapshot, waitForSnapshot } from "../src/ui.ts";

const audioTracks = (state: Awaited<ReturnType<typeof snapshot>>) =>
  state.project.tracks.filter((track) => track.kind === "audio");

test("records a voiceover take onto a new audio track", async ({ page }) => {
  const empty = await newProject(page);
  const tracksBefore = audioTracks(empty).length;

  await page.getByTestId("action-record-voiceover").click();
  const panel = page.getByTestId("voiceover-panel");
  await expect(panel).toHaveAttribute("data-phase", "monitoring");
  await expect(page.getByTestId("voiceover-device")).toHaveValue("synthetic");
  // The steady tone fills the input meter.
  await expect
    .poll(() =>
      page
        .getByTestId("meter-recorder:input")
        .locator("[data-meter-fill]")
        .evaluate((el) => (el as HTMLElement).style.transform),
    )
    .not.toBe("scaleX(0)");

  // Without the countdown the take starts at once.
  const countdown = page.getByTestId("voiceover-countdown");
  if (await countdown.isChecked()) await countdown.uncheck();
  await page.getByTestId("voiceover-record").click();
  await expect(panel).toHaveAttribute("data-phase", "recording");
  await expect(page.getByTestId("timeline-canvas")).toBeVisible();
  await page.waitForTimeout(1500);
  await page.getByTestId("voiceover-stop").click();

  const recorded = await waitForSnapshot(
    page,
    (s) => audioTracks(s).length === tracksBefore + 1 && allClips(s).length === 1,
    "the take on a new audio track",
    20_000,
  );
  const take = allClips(recorded)[0]!;
  expect(take.duration, "about the 1.5 s recorded").toBeGreaterThan(FLICKS_PER_SECOND);
  await expect(panel).toHaveAttribute("data-phase", "monitoring");

  // A discarded take adds nothing.
  await page.getByTestId("voiceover-record").click();
  await expect(panel).toHaveAttribute("data-phase", "recording");
  await page.waitForTimeout(500);
  await page.getByTestId("voiceover-discard").click();
  await expect(panel).toHaveAttribute("data-phase", "monitoring");
  expect(allClips(await snapshot(page))).toHaveLength(1);

  // Over a paused timeline (audio-polish.md §5.4): "Play timeline sound" does not apply, and the
  // take still lands. The switch is a preference, so it is turned back on afterwards.
  const playTimeline = page.getByTestId("voiceover-play-timeline");
  await expect(playTimeline).toBeChecked();
  await playTimeline.uncheck();
  await expect(page.getByTestId("voiceover-timeline-sound")).toBeDisabled();
  await page.getByTestId("voiceover-record").click();
  await expect(panel).toHaveAttribute("data-phase", "recording");
  await page.waitForTimeout(1000);
  await page.getByTestId("voiceover-stop").click();
  await waitForSnapshot(page, (s) => allClips(s).length === 2, "the paused-timeline take", 20_000);
  await expect(panel).toHaveAttribute("data-phase", "monitoring");
  await playTimeline.check();
  await expect(page.getByTestId("voiceover-timeline-sound")).toBeEnabled();

  // Closing the panel closes the recorder; each take is one undo step.
  await page.getByTestId("voiceover-close").click();
  await expect(page.getByTestId("inspector")).toBeVisible();
  await page.keyboard.press("Control+z");
  await waitForSnapshot(page, (s) => allClips(s).length === 1, "the second take undone");
  await page.keyboard.press("Control+z");
  await waitForSnapshot(page, (s) => allClips(s).length === 0, "the take undone");
});
