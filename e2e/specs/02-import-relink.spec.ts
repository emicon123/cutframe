/**
 * Scenario 2 (design `e2e-testing.md` §5): import (incl. the HEVC HLG and the portrait VFR clip),
 * thumbnails appear, missing-media relink. A last test imports the owner's real phone footage when
 * `CUTFRAME_TEST_MEDIA` is set.
 */
import { existsSync, readdirSync, renameSync } from "node:fs";
import { basename, join } from "node:path";

import { expect, test, workDir } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import {
  copyFixture,
  goHome,
  importMedia,
  menu,
  newProject,
  queueDialogs,
  snapshot,
  waitForSnapshot,
} from "../src/ui.ts";

const FILES = [
  "h264-aac.mp4",
  "hevc-hlg-dv84.mov",
  "hevc-portrait-cw90-vfr.mov",
  "image.png",
  "mono-48k.wav",
];

test("fixture media imports with its properties and thumbnails", async ({ page }) => {
  await newProject(page);
  const state = await importMedia(page, FILES.map(fixture));

  const byName = new Map(state.project.media.map((m) => [m.fileName, m]));
  expect([...byName.keys()].sort()).toEqual([...FILES].sort());
  expect(byName.get("h264-aac.mp4")).toMatchObject({ kind: "video", hdr: null });
  expect(byName.get("hevc-hlg-dv84.mov")?.hdr).not.toBeNull();
  // 64x64 coded with a -90° display matrix and dropped frames (VFR).
  expect(byName.get("hevc-portrait-cw90-vfr.mov")).toMatchObject({ kind: "video", status: "online" });
  expect(byName.get("image.png")).toMatchObject({ kind: "image" });
  expect(byName.get("mono-48k.wav")).toMatchObject({ kind: "audio" });

  await expect(page.getByTestId("media-item")).toHaveCount(FILES.length);
  // Every video and image item gets its poster from the media protocol.
  for (const name of FILES.filter((n) => !n.endsWith(".wav"))) {
    const id = byName.get(name)!.id;
    await expect(
      page.locator(`[data-testid="media-item"][data-media-id="${id}"] [data-testid="media-poster"]`),
      `${name} poster`,
    ).toHaveAttribute("data-state", "loaded", { timeout: 30_000 });
  }
});

test("a moved file is found again with Relink", async ({ page }) => {
  await newProject(page);
  const dir = join(workDir(), "relink");
  const original = copyFixture("h264-aac.mp4", dir, "relink-me.mp4");
  await importMedia(page, [original]);

  const project = join(dir, "relink.cutframe");
  await queueDialogs(page, { kind: "save", value: project });
  await menu(page, "file", "save");
  await waitForSnapshot(page, (s) => s.filePath === project && !s.dirty, "saved");
  await goHome(page);

  const moved = join(dir, "moved.mp4");
  renameSync(original, moved);
  await page
    .locator(`[data-testid="recent-project"][data-path="${project.replaceAll("\\", "\\\\")}"]`)
    .click();
  await expect(page.getByTestId("editor")).toBeVisible();
  const offline = await waitForSnapshot(
    page,
    (s) => s.project.media[0]?.status === "offline",
    "the media is offline",
  );
  const id = offline.project.media[0]!.id;
  await expect(page.getByTestId("media-missing-notice")).toBeVisible();

  await page.getByTestId("media-relink-open").click();
  await expect(page.getByTestId("relink-dialog")).toBeVisible();
  await queueDialogs(page, { kind: "open", value: moved });
  await page.locator(`[data-testid="relink-locate"][data-media-id="${id}"]`).click();
  const relinked = await waitForSnapshot(page, (s) => s.project.media[0]?.status === "online", "relinked");
  expect(relinked.project.media[0]!.path).toBe(moved);
  await page.getByTestId("relink-close").click();
  await expect(page.getByTestId("media-missing-notice")).toBeHidden();
});

test("real phone footage from CUTFRAME_TEST_MEDIA imports", async ({ page }) => {
  const dir = process.env.CUTFRAME_TEST_MEDIA;
  test.skip(!dir || !existsSync(dir), "CUTFRAME_TEST_MEDIA is not set to the owner's test media folder");
  const all = readdirSync(dir!, { withFileTypes: true })
    .filter((e) => e.isFile() && /\.(mov|mp4|m4v|mkv|heic|jpe?g|png|mp3|wav|m4a)$/i.test(e.name))
    .map((e) => join(dir!, e.name));
  // `truncated-*` files are damaged on purpose (F1.13): the import rejects them.
  const damaged = all.filter((path) => basename(path).startsWith("truncated-"));
  const files = all.filter((path) => !damaged.includes(path));
  await newProject(page);
  const state = await importMedia(page, files);
  for (const media of state.project.media) {
    expect.soft(media.status, `${media.fileName} imports`).toBe("online");
  }
  for (const path of damaged) {
    await queueDialogs(page, { kind: "open", value: [path] });
    await page.getByTestId("media-import").click();
    // The media bin reports the rejected file by name.
    await expect(page.getByText(basename(path), { exact: false }).first()).toBeVisible();
    expect((await snapshot(page)).project.media.map((m) => m.fileName)).not.toContain(basename(path));
  }
  await goHome(page);
});
