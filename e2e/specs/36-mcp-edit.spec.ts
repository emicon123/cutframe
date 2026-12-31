/**
 * A whole edit by an AI client (task 0920, design `mcp-server.md`): `cutframe --mcp` drives the
 * running app over stdio from import to export. The editor follows live, and every step is one
 * undo step. Runs on the owner's phone footage when `CUTFRAME_TEST_MEDIA` is set, else on fixtures.
 */
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

import type { Page } from "@playwright/test";

import { readAppState } from "../src/app.ts";
import { ffprobe, rate } from "../src/ffprobe.ts";
import { expect, test, workDir } from "../src/fixtures.ts";
import { editThroughMcp, McpClient } from "../src/mcp.ts";
import { copyFixture, goHome, menu, newProject, snapshot, waitForSnapshot } from "../src/ui.ts";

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
