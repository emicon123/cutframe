/**
 * Scene cuts (F3.41, design `motion-analysis.md`): "Split at scene cuts" looks through the clip in the
 * background and splits it where the video cuts to another scene, as one undo step. The committed
 * `scene-cuts.mp4` has cuts at 1 s and 2 s of 3 s.
 */
import { FLICKS_PER_SECOND } from "../src/api.ts";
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

test("a clip is split at its scene cuts, undone in one step", async ({
  page,
}) => {
  test.setTimeout(120_000);
  await newProject(page);
  const file = fixture("scene-cuts.mp4");
  await importMedia(page, [file]);
  const added = await appendToTimeline(page, file);
  await clickClip(page, mainTrack(added).clips[0]!.id);
  await page.getByTestId("scene-cuts-button").click();

  const split = await waitForSnapshot(
    page,
    (s) => mainTrack(s).clips.length === 3,
    "three scenes",
    60_000,
  );
  const starts = mainTrack(split).clips.map(
    (clip) => clip.start / FLICKS_PER_SECOND,
  );
  // Within a frame of the cut.
  for (const [i, start] of starts.entries())
    expect(Math.abs(start - i)).toBeLessThan(0.04);
  await expect(page.getByTestId("sceneCuts-progress")).toHaveCount(0);

  await page.getByTestId("action-undo").click();
  await waitForSnapshot(
    page,
    (s) => mainTrack(s).clips.length === 1,
    "one undo joins them again",
  );
});
