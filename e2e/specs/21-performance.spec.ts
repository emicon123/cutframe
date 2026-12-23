/**
 * Task 0700 (design `performance.md` §8): proxies, the background job list and the render cache.
 * The suite starts with all three automatic options off (`global-setup.ts`); each test sets what it
 * needs, and `afterAll` turns everything off again so later specs keep their timing.
 *
 * That an export never reads a proxy is proven in the engine tests (a red proxy under the hash of a
 * blue original); the export test here checks the same through the UI on real 4K footage.
 */
import { existsSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";

import type { Locator, Page } from "@playwright/test";

import { FLICKS_PER_SECOND, type ProjectSnapshot, type RenderCache } from "../src/api.ts";
import { ffprobe, firstFrame } from "../src/ffprobe.ts";
import { expect, test, workDir } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import {
  compareFrames,
  litShare,
  psnr,
  readDrawnPreview,
  savePreview,
  settledPreview,
  worstBlockDifference,
} from "../src/preview.ts";
import {
  appendToTimeline,
  clickClip,
  clickRuler,
  importMedia,
  mainTrack,
  mediaItem,
  menu,
  newProject,
  playhead,
  queueDialogs,
  snapshot,
  waitForSnapshot,
} from "../src/ui.ts";

const SECOND = FLICKS_PER_SECOND;

/** The smallest 4K file of the test media: 4K30 10-bit HEVC (PQ), 20 s, 49 MB. */
const FOUR_K = "phone-android-4k-hevc-hdr10-pq-20s.mp4";
const fourK = process.env.CUTFRAME_TEST_MEDIA ? join(process.env.CUTFRAME_TEST_MEDIA, FOUR_K) : null;
const noFourK =
  fourK === null ? "CUTFRAME_TEST_MEDIA is not set" : existsSync(fourK) ? null : `${fourK} is missing`;

/** 2 s, 320x180: large enough for hardware encoders, and never "heavy", so only made when asked for. */
const SMALL = "face-pan-2s.mkv";

// --- options --------------------------------------------------------------------------------------

/** The preview's quality menu, open; returns its "Use proxies" entry. The trigger has no test id. */
async function openQualityMenu(page: Page): Promise<Locator> {
  await expect(page.locator("[role=menu]")).toHaveCount(0);
  await page.getByRole("button", { name: /^(Preview quality|Jakość podglądu):/ }).click();
  const item = page.getByTestId("preview-use-proxies");
  await expect(item).toBeVisible();
  return item;
}

async function setUseProxies(page: Page, on: boolean): Promise<void> {
  let item = await openQualityMenu(page);
  if ((await item.getAttribute("aria-checked")) !== String(on)) {
    await item.click();
    item = await openQualityMenu(page);
    await expect(item).toHaveAttribute("aria-checked", String(on));
  }
  await page.keyboard.press("Escape");
  await expect(page.locator("[role=menu]")).toHaveCount(0);
}

async function openCachePreferences(page: Page): Promise<Locator> {
  await menu(page, "edit", "preferences");
  const dialog = page.getByTestId("preferences-dialog");
  await expect(dialog).toBeVisible();
  await dialog.getByRole("tab").nth(5).dispatchEvent("mousedown");
  await expect(page.getByTestId("preferences-video-cache-limit")).toBeVisible();
  return dialog;
}

type Options = { useProxies?: boolean; autoProxies?: boolean; autoRenderCache?: boolean };

/** Sets all options through the UI (what is left out is off) and the default size limit. */
async function setOptions(
  page: Page,
  { useProxies = false, autoProxies = false, autoRenderCache = false }: Options,
): Promise<void> {
  const dialog = await openCachePreferences(page);
  await page.getByTestId("preferences-video-cache-limit").fill("20");
  await page.getByTestId("preferences-auto-proxies").setChecked(autoProxies);
  await page.getByTestId("preferences-auto-render-cache").setChecked(autoRenderCache);
  await page.getByTestId("preferences-save").click();
  await expect(dialog).toBeHidden();
  await setUseProxies(page, useProxies);
}

test.afterAll(async ({ app }) => {
  await newProject(app.page);
  await setOptions(app.page, {});
});

// --- proxies --------------------------------------------------------------------------------------

/** The proxies or rendered parts on disk, each with its time of writing. */
function derivedFiles(kind: "proxies" | "render"): string[] {
  const dir = join(process.env.CUTFRAME_E2E_DATA!, "cache", "cutframe-cache", "video", "v1", kind);
  if (!existsSync(dir)) return [];
  return readdirSync(dir)
    .filter((name) => name.endsWith(".mp4"))
    .map((name) => `${name} ${statSync(join(dir, name)).mtimeMs}`)
    .sort();
}

const badge = (page: Page) => page.getByTestId("preview-proxy-badge");
const readyMark = (page: Page, file: string) => mediaItem(page, file).getByTestId("media-proxy-ready");
const proxyJob = (page: Page) =>
  page.getByTestId(/^job-row-/).filter({ hasText: /Making proxy|Tworzenie proxy/ });

async function openJobs(page: Page): Promise<void> {
  await page.getByTestId("jobs-button").click();
  await expect(page.getByTestId("jobs-list")).toBeVisible();
}

/** The open popover hides the native preview, and with it updates of the "Proxy" badge. */
async function closeJobs(page: Page): Promise<void> {
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("jobs-list")).toHaveCount(0);
}

async function proxyMenu(page: Page, file: string, action: "make" | "remove"): Promise<void> {
  await mediaItem(page, file).click({ button: "right" });
  await page.getByTestId(`media-proxy-${action}`).click();
  await expect(page.locator("[role=menu]")).toHaveCount(0);
}

/** What proxy work must leave alone. */
const work = ({ history, dirty }: ProjectSnapshot) => ({ history, dirty });

async function saveProject(page: Page, name: string): Promise<ProjectSnapshot> {
  const file = join(workDir(), `${name}.cutframe`);
  await queueDialogs(page, { kind: "save", value: file });
  await menu(page, "file", "save");
  return waitForSnapshot(page, (s) => s.filePath === file && !s.dirty, "saved");
}

/** Exports the first half second as 4K H.264. */
async function exportStart(page: Page, name: string): Promise<string> {
  await page.getByTestId("action-export").click();
  await expect(page.getByTestId("export-dialog")).toBeVisible();
  await page.getByTestId("export-target-video").click();
  await page.getByTestId("export-file-name").fill(name);
  await page.getByTestId("export-folder").fill(workDir());
  await page.getByTestId("export-range").selectOption("custom");
  await page.getByTestId("export-range-start").fill("00:00:00:00");
  await page.getByTestId("export-range-end").fill("00:00:00:15");
  if (!(await page.getByTestId("export-resolution").isVisible()))
    await page.getByTestId("export-custom-toggle").click();
  await page.getByTestId("export-resolution").selectOption("p2160");
  await page.getByTestId("export-codec").selectOption("h264");
  await page.getByTestId("export-start").click();
  // The note of an earlier export stays until the next one is done, so look for this file's.
  const done = page.locator(`[data-testid="export-done"][data-path*="${name}"]`);
  await expect(done).toBeVisible({ timeout: 120_000 });
  await expect(page.getByTestId("export-dialog")).toBeHidden();
  return (await done.getAttribute("data-path"))!;
}

test("the cache preferences check the limit and are kept", async ({ page }) => {
  await newProject(page);
  await setOptions(page, {});

  let dialog = await openCachePreferences(page);
  const limit = page.getByTestId("preferences-video-cache-limit");
  for (const wrong of ["4", "501", "7.5", ""]) {
    await limit.fill(wrong);
    await expect(limit, `"${wrong}" GB`).toHaveAttribute("aria-invalid", "true");
  }
  await page.getByTestId("preferences-save").click();
  await expect(dialog, "an invalid limit is not saved").toBeVisible();

  await limit.fill("12");
  await expect(limit).toHaveAttribute("aria-invalid", "false");
  await page.getByTestId("preferences-auto-proxies").setChecked(true);
  await page.getByTestId("preferences-auto-render-cache").setChecked(true);
  await page.getByTestId("preferences-save").click();
  await expect(dialog).toBeHidden();

  dialog = await openCachePreferences(page);
  await expect(limit).toHaveValue("12");
  await expect(page.getByTestId("preferences-auto-proxies")).toBeChecked();
  await expect(page.getByTestId("preferences-auto-render-cache")).toBeChecked();
  await page.getByTestId("preferences-cancel").click();
  await expect(dialog).toBeHidden();
});

test("a proxy made by hand: cancel, make, remove, and clear the cache while it is used", async ({ page }) => {
  await newProject(page);
  await setOptions(page, { useProxies: true });
  const [video, still] = [fixture(SMALL), fixture("image.png")];
  await importMedia(page, [video, still]);
  await appendToTimeline(page, video);
  // Something long to play: 5 s each.
  for (let i = 0; i < 4; i++) await appendToTimeline(page, still);
  await page.getByTestId("action-zoom-to-fit").click();
  const before = work(await saveProject(page, "proxy-by-hand"));

  // Playback holds background work, so a proxy this small is still in the list to be cancelled.
  await page.getByTestId("timeline-canvas").focus();
  await page.keyboard.press("Space");
  await expect
    .poll(async () => {
      const { state, time } = await playhead(page);
      return state === "playing" && time > 0;
    })
    .toBe(true);
  await proxyMenu(page, SMALL, "make");
  await openJobs(page);
  await expect(proxyJob(page)).toHaveCount(1);
  await expect(proxyJob(page)).toContainText(SMALL);
  await expect(proxyJob(page)).toHaveAttribute("data-state", /queued|paused/);
  await proxyJob(page)
    .getByTestId(/^job-cancel-/)
    .click();
  await expect(proxyJob(page)).toHaveCount(0);
  await closeJobs(page);
  expect((await playhead(page)).state, "cancelled while it still played").toBe("playing");
  await page.getByTestId("timeline-canvas").focus();
  await page.keyboard.press("Space");
  await expect.poll(async () => (await playhead(page)).state).toBe("paused");
  // Back onto the video clip.
  await clickRuler(page, SECOND / 2);
  await expect.poll(async () => (await playhead(page)).time).toBeLessThan(SECOND);
  await expect(readyMark(page, SMALL)).toHaveCount(0);
  expect(derivedFiles("proxies")).toEqual([]);

  await proxyMenu(page, SMALL, "make");
  await expect(readyMark(page, SMALL)).toBeVisible({ timeout: 60_000 });
  await expect(badge(page)).toBeVisible();
  expect(derivedFiles("proxies")).toHaveLength(1);

  await proxyMenu(page, SMALL, "remove");
  await expect(readyMark(page, SMALL)).toHaveCount(0);
  await expect(badge(page)).toHaveCount(0);
  await expect.poll(() => derivedFiles("proxies")).toEqual([]);

  await proxyMenu(page, SMALL, "make");
  await expect(readyMark(page, SMALL)).toBeVisible({ timeout: 60_000 });
  await expect(badge(page)).toBeVisible();

  const dialog = await openCachePreferences(page);
  const clear = dialog.getByRole("button", { name: /^(Clear cache…|Wyczyść pamięć podręczną…)$/ });
  await clear.click();
  await dialog.getByRole("button", { name: /^(Clear cache|Wyczyść)$/ }).click();
  // Disabled until the preview let go of the files and they are deleted.
  await expect(clear).toBeEnabled({ timeout: 30_000 });
  await expect(dialog.getByRole("alert")).toHaveCount(0);
  await page.getByTestId("preferences-cancel").click();
  await expect(dialog).toBeHidden();
  await expect(readyMark(page, SMALL)).toHaveCount(0);
  await expect(badge(page)).toHaveCount(0);
  expect(derivedFiles("proxies")).toEqual([]);
  expect(litShare(await readDrawnPreview(page)), "the original is shown again").toBeGreaterThan(0);

  expect(work(await snapshot(page)), "no undo step, nothing to save").toEqual(before);
});

test("4K footage gets a proxy by itself and the preview uses it", async ({ page }, testInfo) => {
  test.skip(noFourK !== null, noFourK ?? "");
  test.setTimeout(240_000);
  await newProject(page);
  await setOptions(page, { useProxies: true, autoProxies: true });

  const imported = await importMedia(page, [fourK!]);
  await openJobs(page);
  await expect(proxyJob(page)).toHaveCount(1, { timeout: 30_000 });
  await expect(proxyJob(page)).toContainText(FOUR_K);
  await expect(proxyJob(page)).toHaveAttribute("data-state", "running", { timeout: 30_000 });
  await expect(readyMark(page, FOUR_K)).toHaveCount(0);
  await expect(readyMark(page, FOUR_K)).toBeVisible({ timeout: 120_000 });
  await expect(proxyJob(page)).toHaveCount(0);
  await closeJobs(page);
  expect(work(await snapshot(page)), "a finished proxy is not an edit").toEqual(work(imported));

  await expect(badge(page), "nothing on the timeline yet").toHaveCount(0);
  await appendToTimeline(page, fourK!);
  await expect(badge(page)).toBeVisible();
  const saved = work(await saveProject(page, "proxy-4k"));
  await page.getByTestId("action-zoom-to-fit").click();
  await clickRuler(page, 2 * SECOND);
  await expect.poll(async () => (await playhead(page)).time).toBeGreaterThan(SECOND);
  const proxy = await settledPreview(page);
  await savePreview(testInfo, "21-proxy", proxy);

  await setUseProxies(page, false);
  await expect(badge(page)).toHaveCount(0);
  const original = await settledPreview(page);
  await savePreview(testInfo, "21-original", original);
  expect(compareFrames(original, proxy).max, "two sources, not the same picture twice").toBeGreaterThan(0);
  expect(worstBlockDifference(original, proxy)).toBeLessThan(8);

  await setUseProxies(page, true);
  await expect(badge(page)).toBeVisible();
  expect(work(await snapshot(page)), "no undo step, nothing to save").toEqual(saved);
});

test("an export with a proxy in the preview is made from the 4K original", async ({ page }, testInfo) => {
  test.skip(noFourK !== null, noFourK ?? "");
  test.setTimeout(300_000);
  await newProject(page);
  await setOptions(page, { useProxies: true, autoProxies: true });
  await importMedia(page, [fourK!]);
  const added = await appendToTimeline(page, fourK!);
  // Found again on disk after the test before this one; made here when this one runs alone.
  await expect(readyMark(page, FOUR_K)).toBeVisible({ timeout: 120_000 });
  await expect(badge(page)).toBeVisible();

  const withProxy = await exportStart(page, "with-proxy");
  await expect(badge(page), "the preview still shows the proxy").toBeVisible();
  const probe = ffprobe(withProxy);
  const video = probe.streams.find((stream) => stream.codec_type === "video");
  expect(video).toMatchObject({ codec_name: "h264", width: 3840, height: 2160 });
  expect(Number(probe.format.duration)).toBeGreaterThan(0.4);
  expect(Number(probe.format.duration)).toBeLessThan(0.7);

  await setUseProxies(page, false);
  await expect(badge(page)).toHaveCount(0);
  const withoutProxy = await exportStart(page, "without-proxy");

  // The picture without proxies is the reference. Its own trip through 1080p shows how far off an
  // export from the proxy would be at least; the export with a proxy must be much closer.
  const reference = firstFrame(withoutProxy);
  const same = psnr(reference, firstFrame(withProxy));
  const throughHd = "scale=1920:1080:flags=area,scale=3840:2160:flags=bicubic";
  const softened = psnr(reference, firstFrame(withoutProxy, throughHd));
  testInfo.annotations.push({
    type: "psnr",
    description: `with proxy ${same.toFixed(1)} dB, through 1080p ${softened.toFixed(1)} dB`,
  });
  expect(same).toBeGreaterThan(softened + 6);

  await setUseProxies(page, true);
  await expect(badge(page)).toBeVisible();
  await proxyMenu(page, FOUR_K, "remove");
  await expect(readyMark(page, FOUR_K)).toHaveCount(0);
  await expect(badge(page)).toHaveCount(0);
  await expect.poll(() => derivedFiles("proxies")).toEqual([]);
  expect(work(await snapshot(page)), "no undo step").toEqual(work(added));
});

// --- render cache ---------------------------------------------------------------------------------

const EFFECTS = 5;

/**
 * Two clips, the first with a stack of blurs: 2 for the video and 6 for each three-pass blur is
 * heavy on every adapter (a discrete GPU needs 24), also with one of them turned off.
 */
async function heavyProject(page: Page): Promise<ProjectSnapshot> {
  const file = fixture(SMALL);
  await importMedia(page, [file]);
  await appendToTimeline(page, file);
  const state = await appendToTimeline(page, file);
  await clickClip(page, mainTrack(state).clips[0]!.id);
  let last = state;
  for (let n = 1; n <= EFFECTS; n++) {
    await page.getByTestId("inspector-effects-add").selectOption("gaussian-blur");
    last = await waitForSnapshot(page, (s) => mainTrack(s).clips[0]?.effects?.length === n, `blur ${n}`);
  }
  return last;
}

/** Waits for ranges that belong to the project as it is now and are all in `state`. */
async function waitForRanges(
  page: Page,
  state: "needed" | "ready",
  timeout = 30_000,
): Promise<RenderCache["ranges"]> {
  let last: RenderCache | null = null;
  await expect
    .poll(
      async () => {
        last = await page.evaluate(() => window.__cutframeE2E!.renderCache());
        if (last === null || last.stale) return "out of date";
        return [...new Set(last.ranges.map((range) => range.state))].join() || "no ranges";
      },
      { message: `the heavy part is ${state}`, timeout },
    )
    .toBe(state);
  return (last as unknown as RenderCache).ranges;
}

/** Runs an entry of the timeline's own menu: a right-click on the free part of the main lane. */
async function timelineMenu(page: Page, entry: "render-preview" | "clear-preview"): Promise<void> {
  const { mainTrack: id, tracks } = (await snapshot(page)).project;
  const index = tracks.findIndex((track) => track.id === id);
  const point = await page.evaluate((lane) => {
    const { timeline } = window.__cutframeE2E!;
    const canvas = timeline.canvas()!;
    const end = Math.max(...timeline.clips().map((clip) => clip.x + clip.width));
    return { x: end + 40, y: timeline.track(lane)!.centerY, right: canvas.x + canvas.width };
  }, index);
  expect(point.x, "free space after the last clip").toBeLessThan(point.right);
  await page.mouse.click(point.x, point.y, { button: "right" });
  await page.getByTestId(`timeline-${entry}`).click();
  await expect(page.locator("[role=menu]")).toHaveCount(0);
}

test("a heavy part is rendered on request, survives undo, plays, and is deleted", async ({ page }) => {
  test.setTimeout(180_000);
  await newProject(page);
  await setOptions(page, {});
  const project = await heavyProject(page);
  const heavy = mainTrack(project).clips[0]!;

  await waitForRanges(page, "needed");
  expect(derivedFiles("render"), "nothing is rendered without being asked").toEqual([]);
  await timelineMenu(page, "render-preview");
  const ranges = await waitForRanges(page, "ready", 90_000);
  expect(ranges).toEqual([{ start: 0, end: heavy.start + heavy.duration, state: "ready" }]);
  const rendered = derivedFiles("render");
  expect(rendered).toHaveLength(1);
  expect(work(await snapshot(page)), "no undo step").toEqual(work(project));

  // An edit of the heavy part: other pictures, so it is not ready any more.
  await page.getByTestId(`inspector-effect-${EFFECTS - 1}-enabled`).click();
  await waitForSnapshot(
    page,
    (s) => mainTrack(s).clips[0]?.effects?.[EFFECTS - 1]?.enabled === false,
    "one blur off",
  );
  await waitForRanges(page, "needed");

  // Undo finds the file again: same file, not written again.
  await menu(page, "edit", "undo");
  const undone = await waitForSnapshot(
    page,
    (s) => mainTrack(s).clips[0]?.effects?.[EFFECTS - 1]?.enabled !== false,
    "the blur back on",
  );
  await waitForRanges(page, "ready", 10_000);
  expect(derivedFiles("render")).toEqual(rendered);

  // Playback runs through the rendered part and out of it. A file the preview cannot read is
  // dropped, so the part is still ready afterwards.
  await clickRuler(page, SECOND / 4);
  await expect.poll(async () => (await playhead(page)).time).toBeLessThan(SECOND);
  await page.getByTestId("timeline-canvas").focus();
  await page.keyboard.press("Space");
  await expect
    .poll(async () => (await playhead(page)).time, { timeout: 20_000 })
    .toBeGreaterThan(heavy.start + heavy.duration + SECOND / 4);
  // On a slow PC it may have reached the end and stopped by itself.
  if ((await playhead(page)).state === "playing") await page.keyboard.press("Space");
  await expect.poll(async () => (await playhead(page)).state).toBe("paused");
  await waitForRanges(page, "ready");
  expect(derivedFiles("render")).toEqual(rendered);

  await timelineMenu(page, "clear-preview");
  await waitForRanges(page, "needed");
  await expect.poll(() => derivedFiles("render")).toEqual([]);
  expect(work(await snapshot(page)), "no undo step").toEqual(work(undone));
});

test("heavy parts are rendered by themselves when that is on", async ({ page }) => {
  await newProject(page);
  await setOptions(page, { autoRenderCache: true });
  await heavyProject(page);
  await waitForRanges(page, "ready", 90_000);
  expect(derivedFiles("render").length).toBeGreaterThan(0);
});
