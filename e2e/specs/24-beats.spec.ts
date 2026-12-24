/**
 * Beats (F3.20, F3.21, design `beats.md`): a made-up 120 BPM track gets a marker on every beat, and
 * the clips of the main track are shortened to end on them, each in one undo step.
 */
import { execFileSync } from "node:child_process";
import { join } from "node:path";

import { FLICKS_PER_SECOND } from "../src/api.ts";
import { expect, test, workDir } from "../src/fixtures.ts";
import { FFMPEG, fixture } from "../src/paths.ts";
import {
  allClips,
  appendToTimeline,
  clickClip,
  importMedia,
  mainTrack,
  newProject,
  waitForSnapshot,
} from "../src/ui.ts";

const S = FLICKS_PER_SECOND;
/** One frame at the default 30 fps. */
const FRAME = S / 30;

/** 20 s of a falling thump every half second. */
function drums(): string {
  const file = join(workDir(), "drums-120.wav");
  const thump = "0.7*exp(-mod(t,0.5)/0.06)*sin(2*PI*90*mod(t,0.5))";
  const source = ["-f", "lavfi", "-i", `aevalsrc='${thump}':d=20:s=48000`];
  execFileSync(FFMPEG, [
    "-hide_banner",
    "-loglevel",
    "error",
    "-y",
    ...source,
    file,
  ]);
  return file;
}

test("clips are cut to the beats of a 120 BPM track", async ({ page }) => {
  await newProject(page);
  const music = drums();
  const film = fixture("numbered-gop.mp4"); // 2 s
  await importMedia(page, [music, film]);
  for (let i = 0; i < 3; i++) await appendToTimeline(page, film);
  const before = await appendToTimeline(page, music);
  const main = new Set(mainTrack(before).clips.map((clip) => clip.id));
  const song = allClips(before).find((clip) => !main.has(clip.id))!;

  await clickClip(page, song.id);
  await page.getByTestId("beats-detect").click();
  await expect(page.getByTestId("beats-clear")).toBeVisible({
    timeout: 30_000,
  });
  await expect(page.getByTestId("beats-count")).toContainText("120");

  // A cut on every beat: the 2 s clips become 0.5 s long.
  await page.getByTestId("beats-every").selectOption("1");
  await page.getByTestId("beats-cut").click();
  const cut = await waitForSnapshot(
    page,
    (s) =>
      mainTrack(s).clips[0]!.duration < mainTrack(before).clips[0]!.duration,
    "the clips are shortened",
  );
  for (const clip of mainTrack(cut).clips) {
    const end = clip.start + clip.duration - song.start;
    const off = Math.abs(end - Math.round(end / (S / 2)) * (S / 2));
    expect(
      off,
      `${clip.id} ends ${off / FRAME} frames off the beat`,
    ).toBeLessThanOrEqual(FRAME);
  }

  await page.getByTestId("action-undo").click();
  await waitForSnapshot(
    page,
    (s) =>
      mainTrack(s).clips[0]!.duration === mainTrack(before).clips[0]!.duration,
    "one undo brings the lengths back",
  );
  await page.getByTestId("action-undo").click();
  await expect(page.getByTestId("beats-clear")).toBeHidden();
});
