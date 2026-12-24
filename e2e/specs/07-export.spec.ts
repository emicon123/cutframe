/**
 * Scenario 7 (design `e2e-testing.md` §5): export a 2-second 1080p H.264 file, then probe it
 * (duration, size, streams) with the pinned `ffprobe`.
 */
import { existsSync } from "node:fs";

import { expect, test, workDir } from "../src/fixtures.ts";
import { ffprobe, rate } from "../src/ffprobe.ts";
import { fixture } from "../src/paths.ts";
import { appendToTimeline, exportDone, importMedia, newProject } from "../src/ui.ts";

test("a 2-second 1080p H.264 export probes as expected", async ({ page }, testInfo) => {
  test.setTimeout(240_000);
  await newProject(page);
  const file = fixture("h264-aac.mp4"); // 1 s video + stereo AAC
  await importMedia(page, [file]);
  await appendToTimeline(page, file);
  await appendToTimeline(page, file);

  await page.getByTestId("action-export").click();
  await expect(page.getByTestId("export-dialog")).toBeVisible();
  await page.getByTestId("export-target-video").click();
  await page.getByTestId("export-file-name").fill("e2e-export");
  await page.getByTestId("export-folder").fill(workDir());
  if (!(await page.getByTestId("export-resolution").isVisible()))
    await page.getByTestId("export-custom-toggle").click();
  await page.getByTestId("export-resolution").selectOption("p1080");
  await page.getByTestId("export-codec").selectOption("h264");
  testInfo.annotations.push({
    type: "summary",
    description: (await page.getByTestId("export-summary").innerText()).trim(),
  });
  await page.getByTestId("export-start").click();

  const done = exportDone(page, "e2e-export");
  await expect(done).toBeVisible({ timeout: 180_000 });
  const path = (await done.getAttribute("data-path"))!;
  expect(path.toLowerCase().startsWith(workDir().toLowerCase())).toBe(true);
  expect(existsSync(path)).toBe(true);

  const probe = ffprobe(path);
  testInfo.annotations.push({
    type: "ffprobe",
    description: JSON.stringify(
      probe.streams.map((s) => [
        s.codec_type,
        s.codec_name,
        s.width,
        s.height,
        s.avg_frame_rate,
        s.sample_rate,
        s.channels,
      ]),
    ),
  });
  expect(Number(probe.format.duration)).toBeGreaterThan(1.9);
  expect(Number(probe.format.duration)).toBeLessThan(2.1);
  const video = probe.streams.filter((s) => s.codec_type === "video");
  expect(video).toHaveLength(1);
  expect(video[0]).toMatchObject({ codec_name: "h264", width: 1920, height: 1080 });
  expect(rate(video[0]!.avg_frame_rate)).toBeCloseTo(30, 1);
  const audio = probe.streams.filter((s) => s.codec_type === "audio");
  expect(audio).toHaveLength(1);
  expect(audio[0]).toMatchObject({ codec_name: "aac", channels: 2 });
});
