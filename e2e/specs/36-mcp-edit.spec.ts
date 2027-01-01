/**
 * A whole edit by an AI client (task 0920, design `mcp-server.md`): `cutframe --mcp` drives the
 * running app over stdio from import to export. The editor follows live, and every step is one
 * undo step. Runs on the owner's phone footage when `CUTFRAME_TEST_MEDIA` is set, else on fixtures.
 * The second test: the project takes the frame rate of the first video (task 1003). The third: the client
 * looks into files that are not on the timeline, finds scene cuts and makes an auto edit (task 1004).
 */
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

import type { Page } from "@playwright/test";

import { readAppState } from "../src/app.ts";
import { ffprobe, rate } from "../src/ffprobe.ts";
import { expect, test, workDir } from "../src/fixtures.ts";
import { editThroughMcp, McpClient } from "../src/mcp.ts";
import { FFMPEG, fixture } from "../src/paths.ts";
import { allClips, copyFixture, goHome, menu, newProject, snapshot, waitForSnapshot } from "../src/ui.ts";

const media = process.env.CUTFRAME_TEST_MEDIA;
const footage = media
  ? (["phone-1080p-h264-sdr-30s.mp4", "phone-portrait-rotation-30s.mp4"].map((f) => join(media, f)) as [
      string,
      string,
    ])
  : null;

async function setConnector(page: Page, on: boolean): Promise<void> {
  await newProject(page);
  await menu(page, "edit", "preferences");
  const dialog = page.getByTestId("preferences-dialog");
  await dialog.getByRole("tab").nth(4).dispatchEvent("mousedown");
  const toggle = page.getByTestId("preferences-mcp-toggle");
  await expect(toggle).toBeEnabled();
  if ((await toggle.isChecked()) !== on) await toggle.click();
  await expect(toggle).toBeChecked({ checked: on });
  await page.getByTestId("preferences-cancel").click();
  await expect(dialog).toBeHidden();
}

test("an AI client makes a whole video", async ({ page }, info) => {
  test.setTimeout(600_000);
  await setConnector(page, true);
  // From the home screen: the client's project has to bring the editor up.
  await goHome(page);

  const films: [string, string] =
    footage?.every((file) => existsSync(file)) === true
      ? footage
      : [
          copyFixture("scene-cuts.mp4", workDir(), "mcp-a.mp4"),
          copyFixture("face-pan-2s.mkv", workDir(), "mcp-b.mkv"),
        ];
  const mcp = new McpClient(readAppState()!.dataDir);
  try {
    const tools = await mcp.listTools();
    expect(tools.length).toBeGreaterThan(50);

    const edit = await editThroughMcp(mcp, films, workDir(), async (name, step) => {
      const before = await snapshot(page);
      await step();
      const after = await waitForSnapshot(
        page,
        (s) => s.revision > before.revision,
        `${name} reaches the editor`,
      );
      expect(after.history.current, name).toBe(before.history.current + 1);
      await menu(page, "edit", "undo");
      const undone = await waitForSnapshot(page, (s) => s.revision > after.revision, `${name} is undone`);
      expect(undone.project.tracks, name).toEqual(before.project.tracks);
      await menu(page, "edit", "redo");
      const redone = await waitForSnapshot(page, (s) => s.revision > undone.revision, `${name} is redone`);
      expect(redone.project.tracks, name).toEqual(after.project.tracks);
    });
    for (const [name, body] of Object.entries(edit.frames))
      await info.attach(`mcp-${name}`, { body, contentType: "image/png" });

    await expect(page.getByTestId("home-screen")).toBeHidden();
    const opened = await snapshot(page);
    expect(opened.filePath).toBe(edit.projectPath);
    expect(opened.dirty).toBe(false);

    // The texts the client wrote are in the export dialog.
    await page.getByTestId("action-export").click();
    await expect(page.getByTestId("export-details-title")).toHaveValue("Zrobione przez AI");
    await expect(page.getByTestId("export-details-chapters")).toHaveValue("00:00 Początek");
    await page.getByTestId("export-cancel").click();

    const probe = ffprobe(edit.exportPath);
    expect(Math.abs(Number(probe.format.duration) - edit.durationSec)).toBeLessThan(0.15);
    await info.attach("mcp-export-probe", {
      body: JSON.stringify(probe, null, 2),
      contentType: "application/json",
    });
    expect(probe.format.format_name).toContain("mp4");
    const video = probe.streams.find((s) => s.codec_type === "video");
    expect(video).toMatchObject({ codec_name: "h264", width: 1280, height: 720, pix_fmt: "yuv420p" });
    expect(rate(video?.avg_frame_rate)).toBeCloseTo(30, 1);
    expect(probe.streams.find((s) => s.codec_type === "audio")).toMatchObject({ codec_name: "aac" });
    const part = ffprobe(edit.part.path).streams.find((s) => s.codec_type === "video");
    expect(Number(part?.nb_frames)).toBe(edit.part.frames);
    expect(readFileSync(edit.srtPath, "utf8")).toContain("Pierwszy napis");
  } finally {
    mcp.close();
    await setConnector(page, false);
  }
});

test("the first video an AI client adds sets the frame rate", async ({ page }) => {
  await setConnector(page, true);
  const mcp = new McpClient(readAppState()!.dataDir);
  try {
    await mcp.listTools();
    await mcp.call("new_project", { discardUnsaved: true });
    const { added } = await mcp.call("import_media", {
      paths: [fixture("h264-444-slices.mp4")],
      waitSec: 60,
    });
    const before = await snapshot(page);
    expect(before.project.settings.frameRate).toEqual({ num: 30, den: 1 });

    const answer = await mcp.call("add_clip", { mediaId: added[0].mediaId });
    expect(answer.frameRateMatched).toBe(25);
    expect(answer).not.toHaveProperty("frameRateWarning");
    const matched = await waitForSnapshot(page, (s) => allClips(s).length > 0, "the clip reaches the editor");
    expect(matched.project.settings.frameRate).toEqual({ num: 25, den: 1 });
    expect(matched.history.current).toBe(before.history.current + 1);

    await mcp.call("undo");
    const undone = await waitForSnapshot(page, (s) => allClips(s).length === 0, "the clip is undone");
    expect(undone.project.settings.frameRate).toEqual({ num: 30, den: 1 });

    // The rate is settled now, so the same clip only warns.
    const again = await mcp.call("add_clip", { mediaId: added[0].mediaId });
    expect(again).not.toHaveProperty("frameRateMatched");
    expect(again.frameRateWarning).toContain("set_project_format with fps 25");
    expect((await mcp.call("get_project_summary")).frameRateWarning).toContain(
      "set_project_format with fps 25",
    );
  } finally {
    mcp.close();
    await setConnector(page, false);
  }
});

test("an AI client looks at the footage first and then makes an auto edit", async ({ page }, info) => {
  test.setTimeout(240_000);
  await setConnector(page, true);
  const song = join(workDir(), "mcp-drums.wav");
  const thump = "0.7*exp(-mod(t,0.5)/0.06)*sin(2*PI*90*mod(t,0.5))";
  const wave = ["-f", "lavfi", "-i", `aevalsrc='${thump}':d=20:s=48000`];
  execFileSync(FFMPEG, ["-hide_banner", "-loglevel", "error", "-y", ...wave, song]);
  const mcp = new McpClient(readAppState()!.dataDir);
  try {
    await mcp.listTools();
    await mcp.call("new_project", { discardUnsaved: true });
    const files = [fixture("scene-cuts.mp4"), fixture("exif-orientation-6.jpg"), song];
    const { added } = await mcp.call("import_media", { paths: files, waitSec: 60 });
    const id = (name: string): string =>
      added.find((item: { name: string; mediaId: string }) => item.name === name).mediaId;
    const [video, photo, music] = [id("scene-cuts.mp4"), id("exif-orientation-6.jpg"), id("mcp-drums.wav")];
    const before = await snapshot(page);

    // Looking changes nothing in the editor.
    const sheet = await mcp.look("capture_media_frames", {
      mediaId: video,
      startSec: 0.5,
      endSec: 1.5,
      count: 6,
    });
    await info.attach("mcp-media-sheet", { body: sheet.picture, contentType: "image/jpeg" });
    expect(sheet.about.frames).toHaveLength(6);
    expect((await mcp.look("capture_media_frames", { mediaId: photo })).about.frames).toHaveLength(1);
    expect(await mcp.refusal("capture_media_frames", { mediaId: music })).toContain("only sound");
    const scenes = await mcp.call("detect_scenes", { mediaId: video });
    expect(scenes.status).toBe("done");
    expect(scenes.result.cuts).toEqual([{ sourceSec: 1 }, { sourceSec: 2 }]);
    const status = await mcp.call("get_job_status", { jobId: scenes.jobId });
    expect(status.result).toEqual(scenes.result);

    const settings = { pace: "fast", lengthSec: 10 };
    expect(await mcp.refusal("plan_auto_edit", settings)).toContain("prepare_auto_edit");
    const ready = await mcp.call("prepare_auto_edit", {
      mediaIds: [video, photo],
      musicMediaId: music,
      waitSec: 120,
    });
    expect(ready.status).toBe("done");
    const plan = await mcp.call("plan_auto_edit", settings);
    expect(plan.bpm).toBeCloseTo(120, 0);
    expect(plan.segments.length).toBeGreaterThan(1);
    const { mediaId, momentSec } = plan.segments[0];
    const other = await mcp.call("plan_auto_edit", { ...settings, excluded: [{ mediaId, momentSec }] });
    expect(other.segments).not.toContainEqual(expect.objectContaining({ mediaId, momentSec }));
    const untouched = await snapshot(page);
    expect(untouched.project.tracks).toEqual(before.project.tracks);
    expect(untouched.history).toEqual(before.history);

    const made = await mcp.call("create_auto_edit", settings);
    const after = await waitForSnapshot(page, (s) => allClips(s).length > 0, "the auto edit is there");
    expect(after.history.current).toBe(before.history.current + 1);
    expect(made.clipIds.length).toBe(allClips(after).length);
    const film = await mcp.look("capture_frame_at", { startSec: 0, endSec: plan.durationSec, count: 8 });
    await info.attach("mcp-timeline-sheet", { body: film.picture, contentType: "image/jpeg" });
    expect(film.about.frames).toHaveLength(8);
    await mcp.call("undo");
    await waitForSnapshot(page, (s) => allClips(s).length === 0, "one undo removes the auto edit");

    // The cuts of a clip, then the split.
    const { clipIds } = await mcp.call("add_clip", { mediaId: video });
    const cuts = await mcp.call("detect_scenes", { clipId: clipIds[0] });
    expect(cuts.result.cuts.map((cut: { atSec: number }) => cut.atSec)).toEqual([1, 2]);
    expect(allClips(await snapshot(page)).filter((c) => c.id === clipIds[0])).toHaveLength(1);
    const split = await mcp.call("detect_scenes", { clipId: clipIds[0], split: true });
    expect(split.result.splits).toBe(2);
  } finally {
    mcp.close();
    await setConnector(page, false);
  }
});
