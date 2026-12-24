/**
 * Speech tools (F3.09-F3.12, design `speech-tools.md` §10): pauses found, reviewed and cut in one
 * undo step; an imported karaoke file edited as a transcript, by a word and by its filler words;
 * a title read aloud by the e2e build's fake voice (`CUTFRAME_E2E_FAKE_VOICE`).
 */
import { execFileSync } from "node:child_process";
import { existsSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import type { Page } from "@playwright/test";

import { FLICKS_PER_SECOND } from "../src/api.ts";
import { readAppState, subtitlesFile } from "../src/app.ts";
import { expect, test, workDir } from "../src/fixtures.ts";
import { FFMPEG } from "../src/paths.ts";
import {
  allClips,
  appendToTimeline,
  importMedia,
  mainTrack,
  menu,
  newProject,
  playhead,
  waitForSnapshot,
} from "../src/ui.ts";

const S = FLICKS_PER_SECOND;
const PHONE = join(process.env.CUTFRAME_TEST_MEDIA ?? "", "phone-1080p-h264-sdr-30s.mp4");
const SECONDS = 10;

/**
 * Ten seconds of the phone clip whose sound stops for the last second of every three: pauses at
 * 2-3, 5-6 and 8-9 s.
 */
function talkingHead(): string {
  const file = join(workDir(), "talking-head.mp4");
  if (existsSync(file)) return file;
  const args = ["-hide_banner", "-loglevel", "error", "-y", "-i", PHONE, "-t", String(SECONDS)];
  const sound = ["-af", "volume='if(lt(mod(t,3),2),1,0)':eval=frame", "-c:a", "aac"];
  execFileSync(FFMPEG, [...args, "-c:v", "copy", ...sound, file]);
  return file;
}

const KARAOKE = `[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,64,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,40,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:04.00,Default,,0,0,0,,{\\k50}Yyy, {\\k50}zażółć {\\k100}gęślą {\\k100}jaźń.
Dialogue: 0,0:00:05.00,0:00:07.00,Default,,0,0,0,,{\\k100}Drugie {\\k100}zdanie.
`;

/** A new project with the clip on the main track; returns the main track's length. */
async function openTalkingHead(page: Page): Promise<number> {
  const file = talkingHead();
  await newProject(page);
  await importMedia(page, [file]);
  return length(await appendToTimeline(page, file));
}

type State = Awaited<ReturnType<typeof newProject>>;
const length = (state: State) =>
  Math.max(0, ...mainTrack(state).clips.map((clip) => clip.start + clip.duration));
const seconds = (flicks: number) => flicks / S;

test.beforeEach(() => {
  test.skip(!existsSync(PHONE), "CUTFRAME_TEST_MEDIA has no phone-1080p-h264-sdr-30s.mp4");
});

test("pauses are found, reviewed and cut in one undo step", async ({ page }) => {
  const before = await openTalkingHead(page);
  await page.getByTestId("left-panel-captions").filter({ visible: true }).click();
  await page.getByTestId("captions-mode-silences").click();
  await page.getByTestId("silences-analyse").click();

  const rows = page.getByTestId("silences-row");
  await expect(rows).toHaveCount(3, { timeout: 30_000 });
  await expect(page.getByTestId("silences-remove")).toBeEnabled();

  // A longer minimum hides them all, and the default brings them back.
  const minimum = page.getByTestId("silences-minimum");
  await minimum.fill("2000");
  await minimum.press("Enter");
  await expect(page.getByTestId("silences-none")).toBeVisible();
  await minimum.fill("500");
  await minimum.press("Enter");
  await expect(rows).toHaveCount(3);

  // A click goes to a second before the pause; the unchecked pause stays.
  await rows.nth(1).getByRole("button").click();
  await expect.poll(async () => seconds((await playhead(page)).time)).toBeCloseTo(4.1, 0);
  await rows.nth(1).getByRole("checkbox").uncheck();
  await page.getByTestId("silences-remove").click();
  const cut = await waitForSnapshot(page, (s) => length(s) < before, "two pauses cut");
  // Each pause of 1 s keeps 0.1 s on both sides.
  expect(seconds(before - length(cut))).toBeGreaterThan(1.4);
  expect(seconds(before - length(cut))).toBeLessThan(1.9);
  await expect(page.getByTestId("silences-analyse-again")).toBeVisible();

  await page.getByTestId("action-undo").click();
  await waitForSnapshot(page, (s) => length(s) === before, "one undo brings both back");
  await expect(rows).toHaveCount(3);
  await expect(rows.nth(1)).toHaveAttribute("data-checked", "false");
});

test("words and filler words are cut in the transcript of an imported karaoke file", async ({ page }) => {
  const before = await openTalkingHead(page);
  const file = subtitlesFile(readAppState()!.dataDir);
  writeFileSync(file, KARAOKE);
  try {
    await menu(page, "file", "import-subtitles");
    await waitForSnapshot(page, (s) => s.project.tracks.some((t) => t.kind === "caption"), "captions");
  } finally {
    rmSync(file);
  }
  await page.getByTestId("captions-mode-transcript").click();
  const words = page.getByTestId("transcript-word");
  await expect(words).toHaveText(["Yyy,", "zażółć", "gęślą", "jaźń.", "Drugie", "zdanie."]);

  // One word of one second, in the video and in the caption.
  await words.nth(2).click();
  await expect.poll(async () => seconds((await playhead(page)).time)).toBeCloseTo(2, 1);
  await page.keyboard.press("Delete");
  const cut = await waitForSnapshot(page, (s) => length(s) < before, "the word cut from the video");
  expect(seconds(before - length(cut))).toBeCloseTo(1, 1);
  await expect(words).toHaveText(["Yyy,", "zażółć", "jaźń.", "Drugie", "zdanie."]);
  await page.getByTestId("action-undo").click();
  await waitForSnapshot(page, (s) => length(s) === before, "one undo brings the word back");
  await expect(words).toHaveCount(6);

  // The Polish hesitation is found and checked by itself.
  await page.getByTestId("transcript-fillers").click();
  await page.getByTestId("fillers-language").selectOption("pl");
  await expect(page.getByTestId("fillers-row")).toHaveCount(1);
  await expect(page.getByTestId("fillers-row")).toHaveAttribute("data-checked", "true");
  await page.getByTestId("fillers-remove").click();
  const clean = await waitForSnapshot(page, (s) => length(s) < before, "the filler word cut");
  expect(seconds(before - length(clean))).toBeCloseTo(0.5, 1);
  await expect(page.getByTestId("fillers-none")).toBeVisible();
  await page.getByTestId("fillers-back").click();
  await expect(words.first()).toHaveText("zażółć");
  await page.getByTestId("action-undo").click();
  await waitForSnapshot(page, (s) => length(s) === before, "one undo brings the filler word back");
});

test("a title is read aloud onto a new audio track", async ({ page }) => {
  await newProject(page);
  await page.getByTestId("action-add-text").click();
  await expect(page.getByTestId("text-edit-dock-input")).toBeFocused();
  await page.keyboard.type("One two three four five");
  await page.keyboard.press("Control+Enter");
  await waitForSnapshot(page, (s) => JSON.stringify(allClips(s)).includes("three"), "the title text");

  await expect(page.getByTestId("read-aloud-voice")).toHaveValue("fake");
  await page.getByTestId("read-aloud-create").click();
  const spoken = (s: State) => s.project.tracks.filter((t) => t.kind === "audio").flatMap((t) => t.clips);
  const done = await waitForSnapshot(page, (s) => spoken(s).length === 1, "the speech clip", 20_000);
  const title = allClips(done).find((clip) => clip.source.kind === "text")!;
  expect(spoken(done)[0]!.start).toBe(title.start);
  await page.getByTestId("action-undo").click();
  await waitForSnapshot(page, (s) => spoken(s).length === 0, "one undo removes the speech");
});
