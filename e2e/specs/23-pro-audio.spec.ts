/**
 * Pro audio (F3.13-F3.24, design `pro-audio.md` §8): noise learned from a clip, a voice effect, the
 * mixer strip with ducking, and the timeline brought to a loudness target; each one undo step. The
 * sound is made with FFmpeg's sources, so no test media is needed.
 */
import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";
import { join } from "node:path";

import type { Page } from "@playwright/test";

import type { ClipSnapshot, ProjectSnapshot, TrackSnapshot } from "../src/api.ts";
import { expect, test, workDir } from "../src/fixtures.ts";
import { FFMPEG } from "../src/paths.ts";
import { allClips, appendToTimeline, clickClip, importMedia, newProject, waitForSnapshot } from "../src/ui.ts";

/** Six seconds: a tone every other second ("speech") over a constant hiss. */
function voice(): string {
  const file = join(workDir(), "pro-audio-voice.wav");
  if (existsSync(file)) return file;
  const sound = "aevalsrc='0.2*sin(2*PI*440*t)*lt(mod(t,2),1)+0.004*(random(0)*2-1)':s=48000:d=6";
  execFileSync(FFMPEG, ["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", sound, file]);
  return file;
}

const clipOf = (state: ProjectSnapshot): ClipSnapshot => allClips(state)[0]!;
const trackOf = (state: ProjectSnapshot): TrackSnapshot =>
  state.project.tracks.find((track) => track.clips.length > 0)!;

/** A new project with the voice on the timeline. */
async function openVoice(page: Page): Promise<ProjectSnapshot> {
  const file = voice();
  await newProject(page);
  await importMedia(page, [file]);
  return appendToTimeline(page, file);
}

const undo = (page: Page) => page.getByTestId("action-undo").click();

test("background noise is learned from the clip, and a voice effect is chosen", async ({ page }) => {
  const clip = clipOf(await openVoice(page));
  await clickClip(page, clip.id);

  await page.getByTestId("reduce-noise").click();
  const cleaned = await waitForSnapshot(page, (s) => clipOf(s).audio?.fx?.denoise === 0.5, "noise learned");
  expect(clipOf(cleaned).audio?.fx?.noiseProfile).toHaveLength(32);
  await expect(page.getByTestId("fx-denoise")).toHaveValue("50");
  await undo(page);
  await waitForSnapshot(page, (s) => !clipOf(s).audio?.fx?.denoise, "one undo turns it off");
  await expect(page.getByTestId("fx-denoise")).toHaveCount(0);

  await page.getByTestId("fx-voice").selectOption("robot");
  await waitForSnapshot(page, (s) => clipOf(s).audio?.fx?.voice?.kind === "robot", "robot voice");
  const amount = page.getByTestId("fx-voice-amount");
  await amount.fill("30");
  await amount.press("Enter");
  await waitForSnapshot(
    page,
    (s) => Math.abs((clipOf(s).audio?.fx?.voice?.amount ?? 0) - 0.3) < 1e-6,
    "a weaker robot",
  );
});

test("the mixer sets a track's pan and ducking, and the timeline reaches a loudness target", async ({
  page,
}) => {
  const track = trackOf(await openVoice(page)).id;
  await page.getByTestId("mixer-toggle").click();
  const pan = page.getByTestId(`mixer-${track}-pan`);
  await pan.fill("-50");
  await pan.press("Enter");
  await waitForSnapshot(page, (s) => trackOf(s).audio?.pan === -0.5, "panned");

  await page.getByTestId(`mixer-${track}-ducking`).click();
  await page.getByTestId(`mixer-${track}-ducking-role`).selectOption("duck");
  const ducked = await waitForSnapshot(
    page,
    (s) => typeof trackOf(s).audio?.ducking === "object",
    "a ducked track",
  );
  expect(trackOf(ducked).audio?.ducking).toMatchObject({ duck: { amount: 14 } });
  await page.keyboard.press("Escape");
  await page.getByTestId("mixer-toggle").click();
  await expect(page.getByTestId("mixer")).toHaveCount(0);

  await page.getByTestId("loudness-button").click();
  await page.getByTestId("loudness-target").selectOption("-23");
  await page.getByTestId("normalize-timeline").click();
  const volume = (s: ProjectSnapshot) => s.project.masterVolume ?? 1;
  await waitForSnapshot(page, (s) => volume(s) !== 1, "the master volume follows the target");
  await page.keyboard.press("Escape");
  await undo(page);
  await waitForSnapshot(page, (s) => volume(s) === 1, "one undo brings the master volume back");
});
