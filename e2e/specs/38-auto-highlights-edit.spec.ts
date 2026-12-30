/**
 * The *Auto* tab (F4.12, F4.13, design `auto-highlights-edit.md`). Highlights: the best parts of a
 * made-up minute avoid its silent and its black stretch, and two of them become upright copies in one
 * undo step. Auto edit: a video with scene cuts and a photo are cut to a made-up 120 BPM track, every
 * cut within a frame of a beat. Real footage: `%CUTFRAME_TEST_MEDIA%`, skipped without it.
 */
import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";
import { basename, join } from "node:path";

import type { Page } from "@playwright/test";

import { FLICKS_PER_SECOND } from "../src/api.ts";
import { expect, test, workDir } from "../src/fixtures.ts";
import { FFMPEG, fixture } from "../src/paths.ts";
import {
  allClips,
  appendToTimeline,
  clipBox,
  importMedia,
  mainTrack,
  mediaItem,
  newProject,
  playhead,
  snapshot,
  waitForSnapshot,
} from "../src/ui.ts";

const S = FLICKS_PER_SECOND;
/** One frame at the default 30 fps. */
const FRAME = S / 30;

const ffmpeg = (...args: string[]) =>
  execFileSync(FFMPEG, ["-hide_banner", "-loglevel", "error", "-y", ...args]);

const SILENT = [20, 28] as const;
const BLACK = [40, 48] as const;

/** 60 s of a moving face with "sentences" of 2.6 s, silent and black for a while. */
function talk(): string {
  const file = join(workDir(), "talk-60s.mkv");
  const speech = `0.4*sin(2*PI*300*t)*lt(mod(t,3),2.6)*(1-between(t,${SILENT.join(",")}))`;
  ffmpeg(
    ...["-stream_loop", "29", "-i", fixture("face-pan-2s.mkv")],
    ...["-f", "lavfi", "-i", `aevalsrc='${speech}':d=60:s=48000`],
    ...["-vf", `drawbox=color=black:t=fill:enable='between(t,${BLACK.join(",")})'`],
    ...["-map", "0:v", "-map", "1:a", "-t", "60", "-c:v", "mpeg4", "-q:v", "3", "-c:a", "flac", file],
  );
  return file;
}

/** 20 s of a falling thump every half second. */
function drums(): string {
  const file = join(workDir(), "drums-120-auto.wav");
  const thump = "0.7*exp(-mod(t,0.5)/0.06)*sin(2*PI*90*mod(t,0.5))";
  ffmpeg("-f", "lavfi", "-i", `aevalsrc='${thump}':d=20:s=48000`, file);
  return file;
}

/** Clip menu → *Auto highlights…* → *Find highlights*, until the list is there. */
async function findHighlights(page: Page, clip: string, timeout: number) {
  const box = await clipBox(page, clip);
  const canvas = (await page.evaluate(() => window.__cutframeE2E!.timeline.canvas()))!;
  const right = Math.min(box.x + box.width, canvas.x + canvas.width);
  await page.mouse.click((Math.max(box.x, canvas.x) + right) / 2, box.centerY, { button: "right" });
  await page.getByTestId("context-auto-highlights").click();
  await expect(page.getByTestId("left-panel-auto").filter({ visible: true })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await page.getByTestId("highlights-find").click();
  await expect(page.getByTestId("highlight-row").first()).toBeVisible({ timeout });
}

/** Selects media items and picks *Auto edit…* in their menu, then *Prepare*. */
async function prepareAutoEdit(page: Page, files: string[], timeout: number) {
  await page.getByTestId("left-panel-media").filter({ visible: true }).click();
  for (const [i, file] of files.entries())
    await mediaItem(page, basename(file)).click({ modifiers: i === 0 ? [] : ["Control"] });
  await mediaItem(page, basename(files[0]!)).click({ button: "right" });
  await page.getByTestId("context-auto-edit").click();
  // The menu belongs to the tab that this hides.
  await expect(page.locator("[role=menu]")).toHaveCount(0);
  await page.getByTestId("auto-edit-prepare").click();
  await expect(page.getByTestId("auto-edit-segment").first()).toBeVisible({ timeout });
}

const ranges = (page: Page) =>
  page
    .getByTestId("highlight-row")
    .evaluateAll((rows) =>
      rows.map((row) => ({
        start: Number((row as HTMLElement).dataset.start),
        end: Number((row as HTMLElement).dataset.end),
      })),
    );

const segments = (page: Page) =>
  page.getByTestId("auto-edit-segment").evaluateAll((items) =>
    items.map((item) => {
      const { media, sample, start, duration } = (item as HTMLElement).dataset;
      return { media: media!, sample: Number(sample), start: Number(start), duration: Number(duration) };
    }),
  );

test("highlights avoid silence and black, and become upright copies in one undo step", async ({ page }) => {
  test.setTimeout(240_000);
  await newProject(page);
  const file = talk();
  await importMedia(page, [file]);
  const before = await appendToTimeline(page, file);
  const recording = mainTrack(before).clips[0]!;

  await findHighlights(page, recording.id, 90_000);
  await page.getByTestId("highlights-length").selectOption("15");
  await expect
    .poll(async () => (await ranges(page)).every((r) => r.end - r.start <= 15 * S), {
      message: "fragments of at most 15 s",
    })
    .toBe(true);
  const found = await ranges(page);
  expect(found.length).toBeGreaterThanOrEqual(2);
  const shared = (r: { start: number; end: number }, [from, to]: readonly [number, number]) =>
    Math.max(0, Math.min(r.end, to * S) - Math.max(r.start, from * S)) / S;
  for (const range of found) {
    expect(shared(range, SILENT), "seconds of silence").toBeLessThan(1);
    expect(shared(range, BLACK), "seconds of black").toBeLessThan(1);
  }

  // Play goes to the fragment and pauses at its end.
  await page.getByTestId("highlight-play").first().click();
  const first = found[0]!;
  await expect.poll(async () => (await playhead(page)).state).toBe("playing");
  await expect
    .poll(async () => (await playhead(page)).state, {
      message: "playback pauses",
      timeout: 40_000,
    })
    .toBe("paused");
  const stopped = (await playhead(page)).time - recording.start;
  expect(Math.abs(stopped - first.end) / S).toBeLessThan(0.5);

  // Only the two best ones, upright.
  const boxes = page.getByTestId("highlight-row").getByRole("checkbox");
  for (let i = 2; i < found.length; i++) await boxes.nth(i).uncheck();
  await page.getByTestId("highlights-vertical").check();
  await page.getByTestId("highlights-add").click();
  const added = await waitForSnapshot(
    page,
    (s) => mainTrack(s).clips.length === 3,
    "two highlights on the timeline",
    90_000,
  );
  expect(added.project.settings).toMatchObject({ width: 1080, height: 1920 });
  const copies = mainTrack(added).clips.slice(1);
  for (const copy of copies) expect(copy.visual).toMatchObject({ fit: "fill" });
  expect(copies.map((copy) => copy.duration).sort()).toEqual(
    found
      .slice(0, 2)
      .map((r) => r.end - r.start)
      .sort(),
  );
  await expect(page.getByTestId("highlights-added")).toBeVisible();

  // Export… of a highlight exports that clip.
  await expect(page.getByTestId("highlight-export")).toHaveCount(2);
  await page.getByTestId("highlight-export").first().click();
  await expect(page.getByTestId("export-range")).toHaveValue("inOut");
  await page.keyboard.press("Escape");
  await expect(page.locator("[data-slot=dialog-overlay], [data-slot=dialog-content]")).toHaveCount(0);

  await page.getByTestId("action-undo").click();
  const undone = await waitForSnapshot(
    page,
    (s) => mainTrack(s).clips.length === 1,
    "one undo takes them away",
  );
  expect(undone.project.settings).toEqual(before.project.settings);
  await expect(page.getByTestId("highlight-export")).toHaveCount(0);
  await expect(page.getByTestId("highlights-add")).toBeEnabled();
});

test("selected media are cut to the beats of a song in one undo step", async ({ page }) => {
  test.setTimeout(150_000);
  await newProject(page);
  const music = drums();
  const film = fixture("scene-cuts.mp4"); // cuts at 1 s and 2 s of 3 s
  const photo = fixture("image.png");
  const before = await importMedia(page, [music, film, photo]);
  const media = (path: string) => before.project.media.find((m) => m.fileName === basename(path))!.id;

  await prepareAutoEdit(page, [film, photo, music], 60_000);
  await page.getByTestId("auto-edit-pace").selectOption("fast");
  await page.getByTestId("auto-edit-length").selectOption("15");
  await expect(page.getByTestId("auto-edit-ends-early")).toBeVisible();
  await expect(page.getByTestId("auto-edit-create")).toBeEnabled();
  const planned = await segments(page);
  expect(new Set(planned.map((segment) => segment.media))).toEqual(new Set([media(film), media(photo)]));

  // Another moment instead of the photo: it has only the one, so it leaves the edit.
  const picture = page.locator(`[data-testid="auto-edit-segment"][data-media="${media(photo)}"]`);
  await picture.getByTestId("auto-edit-another").click();
  await expect(picture).toHaveCount(0);
  await expect(page.getByTestId("auto-edit-create")).toBeEnabled();
  const reviewed = await segments(page);

  await page.getByTestId("auto-edit-create").click();
  const made = await waitForSnapshot(
    page,
    (s) => mainTrack(s).clips.length === reviewed.length,
    "the edit is on the timeline",
  );
  const cuts = mainTrack(made).clips;
  expect(cuts.map(({ start, duration }) => ({ start, duration }))).toEqual(
    reviewed.map(({ start, duration }) => ({ start, duration })),
  );
  for (const clip of cuts) {
    const end = clip.start + clip.duration;
    const off = Math.abs(end - Math.round(end / (S / 2)) * (S / 2));
    expect(off / FRAME, "frames off the beat").toBeLessThanOrEqual(1);
    const sourceIn = Number(clip.source.sourceIn);
    for (const cut of [1, 2])
      expect(sourceIn < cut * S - FRAME && sourceIn + clip.duration > cut * S + FRAME, `cut at ${cut} s`).toBe(
        false,
      );
  }
  const main = new Set(cuts.map((clip) => clip.id));
  const song = allClips(made).filter((clip) => !main.has(clip.id));
  expect(song).toHaveLength(1);
  expect(song[0]!.source.media).toBe(media(music));
  await expect(page.getByTestId("auto-edit-created")).toBeVisible();

  await page.getByTestId("action-undo").click();
  await waitForSnapshot(page, (s) => allClips(s).length === 0, "one undo takes it all away");
  await expect(page.getByTestId("auto-edit-create")).toBeEnabled();
});

test("real footage: a talking head has highlights, phone media become an edit", async ({ page }) => {
  const dir = process.env.CUTFRAME_TEST_MEDIA ?? "";
  const talking = join(dir, "people", "talking-1080p-ccbysa.webm");
  const phone = ["phone-1080p-h264-sdr-30s.mp4", "phone-portrait-rotation-30s.mp4", "photo-iphone-4032x3024.heic"].map(
    (name) => join(dir, name),
  );
  const music = join(dir, "audio-song-44k-stereo-2min.mp3");
  test.skip(
    !dir || ![talking, music, ...phone].every((file) => existsSync(file)),
    "CUTFRAME_TEST_MEDIA has no people\\talking-1080p-ccbysa.webm, phone media or song",
  );
  test.setTimeout(420_000);
  await newProject(page);
  await importMedia(page, [talking, music, ...phone]);
  const state = await appendToTimeline(page, talking);

  await findHighlights(page, mainTrack(state).clips[0]!.id, 180_000);
  await page.getByTestId("highlights-length").selectOption("15");
  await expect.poll(async () => (await ranges(page)).length).toBeGreaterThanOrEqual(3);

  await prepareAutoEdit(page, [...phone, music], 180_000);
  await expect(page.getByTestId("auto-edit-create")).toBeEnabled();
  const reviewed = await segments(page);
  expect(reviewed.length).toBeGreaterThan(3);
  await page.getByTestId("auto-edit-create").click();
  await waitForSnapshot(
    page,
    (s) => mainTrack(s).clips.length === 1 + reviewed.length,
    "the edit follows the recording",
  );
  await page.getByTestId("action-undo").click();
  await waitForSnapshot(page, (s) => mainTrack(s).clips.length === 1, "one undo");
  expect((await snapshot(page)).project.media).toHaveLength(5);
});
