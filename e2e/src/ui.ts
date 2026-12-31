/**
 * Small steps the specs share. They drive the UI through `data-testid`s and read state through
 * `window.__cutframeE2E`; none of them changes the project except through the UI.
 */
import { copyFileSync, mkdirSync } from "node:fs";
import { basename, join } from "node:path";

import { expect, type Locator, type Page } from "@playwright/test";

import type { DialogAnswer, DialogRequest, ProjectSnapshot } from "./api.ts";
import { workDir } from "./fixtures.ts";
import { fixture } from "./paths.ts";

// --- __cutframeE2E -------------------------------------------------------------------------------

/** Queues answers for the next native dialogs (FIFO). Always queue before the action. */
export async function queueDialogs(page: Page, ...answers: DialogAnswer[]): Promise<void> {
  await page.evaluate((a) => window.__cutframeE2E?.dialogs.push(...a), answers);
}

export async function dialogRequests(page: Page): Promise<DialogRequest[]> {
  return page.evaluate(() => window.__cutframeE2E?.dialogs.requests() ?? []);
}

export async function snapshot(page: Page): Promise<ProjectSnapshot> {
  const state = await page.evaluate(() => window.__cutframeE2E?.snapshot() ?? null);
  if (!state) throw new Error("no project state yet");
  return state;
}

/** Polls the snapshot until `check` is true; returns that snapshot. */
export async function waitForSnapshot(
  page: Page,
  check: (state: ProjectSnapshot) => boolean,
  message = "project state",
  timeout?: number,
): Promise<ProjectSnapshot> {
  let last: ProjectSnapshot | null = null;
  await expect
    .poll(
      async () => {
        last = await page.evaluate(() => window.__cutframeE2E?.snapshot() ?? null);
        return last !== null && check(last);
      },
      { message, timeout },
    )
    .toBe(true);
  return last as unknown as ProjectSnapshot;
}

export async function playhead(page: Page) {
  return page.evaluate(() => window.__cutframeE2E!.playhead());
}

export const allClips = (state: ProjectSnapshot) => state.project.tracks.flatMap((track) => track.clips);
export const mainTrack = (state: ProjectSnapshot) =>
  state.project.tracks.find((track) => track.id === state.project.mainTrack)!;

// --- navigation -----------------------------------------------------------------------------------

/** Runs `menu-item-<action>` from the main menu `menu-<menu>`. */
export async function menu(
  page: Page,
  menuName: "file" | "edit" | "clip" | "insert" | "ai" | "view" | "help",
  action: string,
  /** The submenu that has the action. */
  submenu?: "nudge" | "keyframes" | "compound" | "shapes",
): Promise<void> {
  // A menu that was just used stays in the DOM for its closing animation; its items are not
  // clickable any more, so wait for it to go first.
  await expect(page.locator("[role=menu]")).toHaveCount(0);
  const item = page.getByTestId(`menu-item-${action}`);
  // Right after a menu or dialog closed, the trigger can miss the first press; press it again.
  for (let attempt = 0; attempt < 3 && !(await item.isVisible()); attempt++) {
    await page.getByTestId(`menu-${menuName}`).click();
    if (submenu) await page.getByTestId(`menu-sub-${submenu}`).click();
    await item.waitFor({ state: "visible", timeout: 2000 }).catch(() => undefined);
  }
  await item.click();
}

/**
 * Back to the home screen from wherever the last test left the app: closes open dialogs and
 * discards unsaved changes. Also clears the dialog queue.
 */
export async function goHome(page: Page): Promise<void> {
  await page.evaluate(() => window.__cutframeE2E?.dialogs.clear());
  if (await page.getByTestId("home-screen").isVisible()) return;
  for (let i = 0; i < 3 && (await page.locator("[role=dialog]").count()) > 0; i++) {
    await page.keyboard.press("Escape");
  }
  await menu(page, "file", "go-home");
  const unsaved = page.getByTestId("unsaved-discard");
  const home = page.getByTestId("home-screen");
  await expect(unsaved.or(home)).toBeVisible();
  if (await unsaved.isVisible()) await unsaved.click();
  await expect(home).toBeVisible();
}

/** A new, empty project in the editor, starting from wherever the app is. */
export async function newProject(page: Page): Promise<ProjectSnapshot> {
  await goHome(page);
  const before = (await page.evaluate(() => window.__cutframeE2E?.snapshot()?.revision)) ?? -1;
  await page.getByTestId("home-new-project").click();
  await expect(page.getByTestId("editor")).toBeVisible();
  return waitForSnapshot(
    page,
    (s) => s.revision > before && allClips(s).length === 0,
    "a new, empty project",
  );
}

/** File → Exit, as a user quits (the menu lives in the editor, so a new project is opened first). */
export async function quitApp(page: Page): Promise<void> {
  await newProject(page);
  await menu(page, "file", "exit").catch((error: unknown) => {
    // The app can be gone before Playwright hears that its click arrived.
    if (!page.isClosed()) throw error;
  });
}

// --- media ----------------------------------------------------------------------------------------

/** Copies fixtures into this run's work folder (for specs that rename or move files). */
export function copyFixture(name: string, toDir = workDir(), as = name): string {
  mkdirSync(toDir, { recursive: true });
  const target = join(toDir, as);
  copyFileSync(fixture(name), target);
  return target;
}

/** Imports `paths` through the media bin's Import button and the dialog queue. */
export async function importMedia(page: Page, paths: string[]): Promise<ProjectSnapshot> {
  const before = (await snapshot(page)).project.media.length;
  await queueDialogs(page, { kind: "open", value: paths });
  // The left panel keeps its tab across projects: a spec that left it on the library hides the bin.
  await page.getByTestId("left-panel-media").filter({ visible: true }).click();
  await page.getByTestId("media-import").click();
  return waitForSnapshot(
    page,
    (s) => s.project.media.length >= before + paths.length,
    `${paths.length} imported`,
  );
}

/** The media bin item of `fileName`. */
export const mediaItem = (page: Page, fileName: string) =>
  page.getByTestId("media-item").filter({ has: page.getByText(fileName, { exact: true }) });

/** Appends the imported `path` to the timeline with its item's "+" button. */
export async function appendToTimeline(page: Page, path: string): Promise<ProjectSnapshot> {
  const state = await snapshot(page);
  const media = state.project.media.find((m) => m.path === path || m.fileName === basename(path));
  if (!media) throw new Error(`${path} is not imported`);
  const before = allClips(state).length;
  const item = page.locator(`[data-testid="media-item"][data-media-id="${media.id}"]`);
  await item.hover();
  await item.locator("[data-action=append]").click();
  return waitForSnapshot(page, (s) => allClips(s).length > before, `${media.fileName} on the timeline`);
}

// --- timeline -------------------------------------------------------------------------------------

/** The scrolling track list around the timeline canvas; only part of it shows in a small window. */
const TRACK_LIST = "xpath=ancestor::*[contains(concat(' ', @class, ' '), ' overflow-y-auto ')][1]";

/**
 * A clip's box in client px. Its track is scrolled into view first when the window is too low to
 * show every track (the CI runner's screen is small), so the mouse can reach it.
 */
export async function clipBox(page: Page, id: string) {
  const measure = () => page.evaluate((clip) => window.__cutframeE2E!.timeline.clip(clip), id);
  let box = await measure();
  if (!box) throw new Error(`clip ${id} has no box on the timeline`);
  await page
    .getByTestId("timeline-canvas")
    .locator(TRACK_LIST)
    .evaluate(
      (list, lane) => {
        const view = list.getBoundingClientRect();
        if (lane.top < view.top) list.scrollTop -= view.top - lane.top;
        else if (lane.bottom > view.bottom) list.scrollTop += lane.bottom - view.bottom;
      },
      { top: box.y, bottom: box.y + box.height },
    );
  box = await measure();
  if (!box) throw new Error(`clip ${id} has no box on the timeline`);
  return box;
}

/** Clicks the body of a clip on the timeline canvas (selects it), in the middle of what shows. */
export async function clickClip(
  page: Page,
  id: string,
  modifiers: ("Shift" | "Control")[] = [],
): Promise<void> {
  const box = await clipBox(page, id);
  const canvas = (await page.evaluate(() => window.__cutframeE2E!.timeline.canvas()))!;
  const left = Math.max(box.x, canvas.x);
  const right = Math.min(box.x + box.width, canvas.x + canvas.width);
  if (left >= right) throw new Error(`clip ${id} is scrolled out of the timeline`);
  await page.mouse.move((left + right) / 2, box.centerY);
  for (const key of modifiers) await page.keyboard.down(key);
  await page.mouse.down();
  await page.mouse.up();
  for (const key of modifiers) await page.keyboard.up(key);
}

/** A mouse drag in small steps, as a hand would do it. */
export async function drag(
  page: Page,
  from: { x: number; y: number },
  to: { x: number; y: number },
): Promise<void> {
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move(from.x + (to.x - from.x) / 4, from.y + (to.y - from.y) / 4, { steps: 4 });
  await page.mouse.move(to.x, to.y, { steps: 12 });
  await page.mouse.up();
}

/**
 * Where a point of the clip's source picture (0..1) is on the page, once the engine has published the
 * clip's mapping: `region` while "Track object" or a cutout brush is on, `mask` while the handles of
 * a mask or a body box are shown.
 */
export async function sourceMapping(page: Page, clip: string, of: "region" | "mask" = "region") {
  await expect
    .poll(() => page.evaluate(([id, key]) => window.__cutframeE2E!.preview()[key]?.clip === id, [clip, of] as const), {
      message: "the engine publishes the clip's source mapping",
    })
    .toBe(true);
  const { dpr, [of]: region } = await page.evaluate(() => window.__cutframeE2E!.preview());
  const picture = await page.getByTestId("preview-area").locator("> div.relative").boundingBox();
  if (!picture || !region) throw new Error("no preview picture");
  return (u: number, v: number) => ({
    x: picture.x + (region.origin.x + u * region.u.x + v * region.v.x) / dpr,
    y: picture.y + (region.origin.y + u * region.u.y + v * region.v.y) / dpr,
  });
}

/** Moves the playhead by clicking the ruler above the tracks at `time` (flicks). */
export async function clickRuler(page: Page, time: number): Promise<void> {
  await page
    .getByTestId("timeline-canvas")
    .locator(TRACK_LIST)
    .evaluate((list) => (list.scrollTop = 0));
  const { x, y } = await page.evaluate((t) => {
    const timeline = window.__cutframeE2E!.timeline;
    return { x: timeline.timeToX(t)!, y: timeline.canvas()!.y + 6 };
  }, time);
  await page.mouse.click(x, y);
}

/**
 * The finished export called `name`. By name, because the export dialog shows the previous export
 * until a new one starts.
 */
export const exportDone = (page: Page, name: string): Locator =>
  page.locator(`[data-testid="export-done"][data-path*="${name}"]`);
