/**
 * A whole edit by an AI client (task 0920, design `mcp-server.md`): `cutframe --mcp` drives the
 * running app over stdio from import to export. The editor follows live, and every step is one
 * undo step. Runs on the owner's phone footage when `CUTFRAME_TEST_MEDIA` is set, else on fixtures.
 * The second test: the project takes the frame rate of the first video (task 1003). The third: the client
 * looks into files that are not on the timeline, finds scene cuts and makes an auto edit (task 1004). The
 * fourth: auto enhance, a cover, cutouts and object removal, each undoable, and no model downloaded
 * (task 1005). The cutout models of the e2e build are made up; that of the search is missing. The fifth:
 * styled titles, a template, an own style and karaoke captions without a shape (task 1006). The sixth:
 * clips cut to the beats of a song, a cleaned voice over ducked music, the video at -14 LUFS (task 1007).
 */
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import type { Page } from "@playwright/test";

import { readAppState } from "../src/app.ts";
import { ffprobe, firstFrame, rate } from "../src/ffprobe.ts";
import { expect, test, workDir } from "../src/fixtures.ts";
import { editThroughMcp, McpClient } from "../src/mcp.ts";
import { FFMPEG, fixture } from "../src/paths.ts";
import type { Frame } from "../src/preview.ts";
import {
  allClips,
  copyFixture,
  goHome,
  menu,
  newProject,
  queueDialogs,
  snapshot,
  waitForSnapshot,
} from "../src/ui.ts";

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

/** One step of the history, which undo and redo take back and repeat. */
async function oneStep(page: Page, mcp: McpClient, name: string, step: () => Promise<void>): Promise<void> {
  const before = await snapshot(page);
  await step();
  const after = await waitForSnapshot(page, (s) => s.revision > before.revision, `${name} is there`);
  expect(after.history.current, name).toBe(before.history.current + 1);
  await mcp.call("undo");
  const undone = await waitForSnapshot(page, (s) => s.revision > after.revision, `${name} is undone`);
  expect(undone.project.tracks, name).toEqual(before.project.tracks);
  await mcp.call("redo");
  const redone = await waitForSnapshot(page, (s) => s.revision > undone.revision, `${name} is back`);
  expect(redone.project.tracks, name).toEqual(after.project.tracks);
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

test("an AI client uses the local AI tools", async ({ page }, info) => {
  test.skip(process.env.CUTFRAME_E2E_CUTOUT_MODELS !== undefined, "needs the made-up models");
  test.setTimeout(300_000);
  await setConnector(page, true);
  const mcp = new McpClient(readAppState()!.dataDir);
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const clip = async (id: string): Promise<any> =>
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    (await mcp.call("get_project_summary")).tracks
      .flatMap((t: any) => t.clips)
      .find((c: any) => c.clipId === id);
  try {
    await mcp.listTools();
    await mcp.call("new_project", { discardUnsaved: true });
    const paths = [fixture("face-pan-2s.mkv")];
    const { added } = await mcp.call("import_media", { paths, waitSec: 60 });
    const id: string = (await mcp.call("add_clip", { mediaId: added[0].mediaId })).clipIds[0];

    // The search model is the user's to download.
    for (const [tool, args] of [
      ["search_content", { query: "portret" }],
      ["index_content", {}],
    ] as const)
      expect(await mcp.refusal(tool, args)).toContain("Download");
    expect(await mcp.call("get_project_summary")).not.toHaveProperty("runningJobs");

    const plain = await mcp.frame(1);
    await oneStep(page, mcp, "auto enhance", async () => {
      const { adjusted } = await mcp.call("auto_adjust", { clipIds: [id] });
      expect(Object.keys(adjusted[0].adjust.params).length).toBeGreaterThan(0);
    });
    expect((await mcp.frame(1)).equals(plain)).toBe(false);
    await mcp.call("undo");

    const { status, result } = await mcp.call("suggest_covers", { waitSec: 120 });
    expect(status).toBe("done");
    expect(result.covers.length).toBeGreaterThan(0);
    const coverAtSec = result.covers.at(-1).atSec;
    const outputPath = join(workDir(), "mcp-cover.mp4");
    const video = { outputPath, overwrite: true, waitSec: 120 };
    expect(await mcp.refusal("export_video", { ...video, coverAtSec: 99 })).toContain("coverAtSec");
    expect(await mcp.call("export_video", { ...video, coverAtSec })).toMatchObject({ status: "done" });
    const pictures = ffprobe(outputPath).streams.filter((stream) => stream.codec_type === "video");
    expect(pictures, "the film and its cover").toHaveLength(2);

    await oneStep(page, mcp, "background removed", async () => {
      const answer = await mcp.call("remove_background", { clipIds: [id], waitSec: 120 });
      expect(answer).toMatchObject({ status: "done", backgroundRemoved: true });
    });
    expect((await clip(id)).cutout).toEqual({ backgroundRemoved: true, subject: "people", state: "ready" });
    await info.attach("mcp-cutout", { body: await mcp.frame(1), contentType: "image/png" });
    const steps = (await snapshot(page)).history.current;
    await mcp.call("remove_background", { clipIds: [id], waitSec: 120 });
    expect((await snapshot(page)).history.current, "on already").toBe(steps);

    const { effects } = await mcp.call("list_effects");
    const following = effects.filter((e: { needsCutout?: boolean }) => e.needsCutout);
    expect(following.map((e: { effectId: string }) => e.effectId)).toEqual(
      expect.arrayContaining(["person-outline", "person-glow", "person-trail"]),
    );
    await oneStep(page, mcp, "outline", async () => {
      const args = { clipIds: [id], effectId: "person-outline", waitSec: 120 };
      expect(await mcp.call("apply_effect", args)).toMatchObject({ status: "done" });
    });
    await info.attach("mcp-outline", { body: await mcp.frame(1), contentType: "image/png" });
    await oneStep(page, mcp, "background back", async () => {
      await mcp.call("remove_background", { clipIds: [id], enabled: false });
    });
    expect((await clip(id)).cutout.backgroundRemoved).toBe(false);
    await mcp.call("undo", { steps: 3 });
    expect(await clip(id)).not.toHaveProperty("cutout");

    // At 1.0 s the portrait spans x 115..205, y 45..135 of 320 x 180.
    const box = { clipId: id, atSec: 1, centerX: 0.5, centerY: 0.5, width: 0.24, height: 0.44 };
    expect(await mcp.refusal("track_object", { ...box, centerX: 0.95 })).toContain("outside the picture");
    const tracked = await mcp.call("track_object", { ...box, waitSec: 120 });
    const regionId: string = tracked.result.regionId;
    expect((await clip(id)).trackedObjects).toEqual([
      expect.objectContaining({ regionId, kind: "object", name: "Object 1" }),
    ]);
    const removal = async () => (await clip(id)).trackedObjects[0].removal;
    expect(await mcp.refusal("restore_object", { clipId: id, regionId })).toContain("nothing to restore");
    const whole = await mcp.frame(1);
    await oneStep(page, mcp, "object removed", async () => {
      const args = { clipId: id, regionId, margin: 0.5, waitSec: 180 };
      expect((await mcp.call("remove_object", args)).result).toMatchObject({ regionId, removed: true });
    });
    expect(await removal()).toBe("removed");
    const without = await mcp.frame(1);
    await info.attach("mcp-object-removed", { body: without, contentType: "image/png" });
    expect(without.equals(whole)).toBe(false);
    await oneStep(page, mcp, "object restored", async () => {
      await mcp.call("restore_object", { clipId: id, regionId });
    });
    expect(await removal()).toBe("shownAgain");
    expect((await mcp.frame(1)).equals(whole)).toBe(true);
    // The work is kept: no job this time.
    await oneStep(page, mcp, "removed again", async () => {
      expect(await mcp.call("remove_object", { clipId: id, regionId })).not.toHaveProperty("jobId");
    });
    expect((await mcp.frame(1)).equals(without)).toBe(true);

    // A cancelled job leaves the video as it is.
    const before = await snapshot(page);
    const { jobId } = await mcp.call("remove_object", { clipId: id, regionId, margin: 0.4, waitSec: 0 });
    expect((await mcp.call("cancel_job", { jobId })).status).toBe("cancelled");
    expect((await snapshot(page)).history).toEqual(before.history);
  } finally {
    mcp.close();
    await setConnector(page, false);
  }
});

/** Two captions, the first with a time for every word. */
const KARAOKE = `[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,64,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,40,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:10.00,0:00:12.00,Default,,0,0,0,,{\\k100}Zażółć {\\k100}gęślą
Dialogue: 0,0:00:12.00,0:00:13.00,Default,,0,0,0,,jaźń
`;

/** The share of the pixels of `frame` that `is` holds for. */
function share(frame: Frame, is: (r: number, g: number, b: number) => boolean): number {
  let count = 0;
  for (let i = 0; i < frame.rgba.length; i += 4)
    if (is(frame.rgba[i]!, frame.rgba[i + 1]!, frame.rgba[i + 2]!)) count++;
  return count / (frame.width * frame.height);
}
const yellow = (r: number, g: number, b: number) => r > 200 && g > 160 && b < 80;
const blue = (r: number, g: number, b: number) => r < 80 && g < 80 && b > 170;

test("an AI client styles texts and captions", async ({ page }, info) => {
  test.setTimeout(300_000);
  await setConnector(page, true);

  // An own style, saved in the editor: a title with the Yellow pop look.
  await page.getByTestId("action-add-text").click();
  await page.getByTestId("left-panel-library").filter({ visible: true }).click();
  await page.getByTestId("library-kind-text").click();
  await page.getByTestId("text-library-styles").click();
  await page.getByTestId("text-style-yellowPop").click();
  await page.getByTestId("inspector-text-save-style").click();
  await page.getByTestId("save-text-style-name").fill("MCP style");
  await page.getByTestId("save-text-style-confirm").click();
  await expect(page.getByTestId("save-text-style-name")).toBeHidden();

  const mcp = new McpClient(readAppState()!.dataDir);
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const tracks = async (): Promise<any[]> => (await mcp.call("get_project_summary")).tracks;
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const clip = async (id: string): Promise<any> =>
    (await tracks()).flatMap((t) => t.clips).find((c) => c.clipId === id);
  const look = async (name: string, atSec: number): Promise<Frame> => {
    const body = await mcp.frame(atSec);
    await info.attach(`mcp-${name}`, { body, contentType: "image/png" });
    const file = join(workDir(), `mcp-${name}.png`);
    writeFileSync(file, body);
    return firstFrame(file);
  };
  try {
    await mcp.listTools();
    await mcp.call("new_project", { discardUnsaved: true });

    const { fonts } = await mcp.call("list_fonts", { query: "anton" });
    expect(fonts[0]).toMatchObject({ family: "Anton", source: "bundled" });
    const styles = await mcp.call("list_text_styles");
    expect(styles.styles).toHaveLength(15);
    expect(styles.captionStyles).toHaveLength(5);
    expect(styles.templates).toHaveLength(13);
    const own = styles.ownStyles.find((s: { name: string }) => s.name === "MCP style");
    expect(own.style).toMatchObject({ fontFamily: "Anton", color: "#ffd400ff" });

    // A title and a lower third without a shape.
    const before = (await snapshot(page)).history;
    const place = { startSec: 0, durationSec: 3 };
    expect(
      await mcp.refusal("add_text", {
        content: "x",
        ...place,
        fontFamily: "Antonn",
      }),
    ).toContain("similar: Anton (bundled)");
    expect(
      await mcp.refusal("add_text", {
        content: "x",
        ...place,
        outline: { width: 1 },
      }),
    ).toContain("outline.width");
    expect((await snapshot(page)).history).toEqual(before);
    let title = "";
    await oneStep(page, mcp, "title", async () => {
      const style = {
        fontFamily: "anton",
        fontSize: 160,
        color: "#ffd400",
        outline: { width: 0.1 },
        shadow: {},
      };
      title = (
        await mcp.call("add_text", {
          content: "Wielki tytuł",
          ...place,
          ...style,
        })
      ).clipIds[0];
    });
    expect((await clip(title)).textStyle).toEqual({
      fontFamily: "Anton",
      fontSize: 160,
      color: "#ffd400ff",
      outline: { color: "#000000ff", width: 0.1 },
      shadow: { color: "#00000099", blur: 0.06, distance: 0.06, angle: 45 },
    });
    expect(share(await look("title", 1), yellow)).toBeGreaterThan(0.01);
    await oneStep(page, mcp, "lower third", async () => {
      await mcp.call("add_text", {
        content: "Jan Kowalski\nReżyser",
        startSec: 3,
        durationSec: 3,
        fontSize: 54,
        align: "left",
        background: { color: "#0000ff", padding: 0.4 },
        positionX: -0.25,
        positionY: 0.32,
      });
    });
    expect(share(await look("lower-third", 4), blue)).toBeGreaterThan(0.01);

    // A template, and the own style over its look.
    let fromTemplate = "";
    await oneStep(page, mcp, "template", async () => {
      const args = { template: "bigTitle", content: "Rozdział", startSec: 6, durationSec: 3 };
      fromTemplate = (await mcp.call("add_text_template", args)).clipId;
    });
    expect(await clip(fromTemplate)).toMatchObject({
      text: "Rozdział",
      durationSec: 3,
      animations: {
        in: { effectId: "zoom-in" },
        out: { effectId: "fade-out" },
      },
    });
    await oneStep(page, mcp, "own style", async () => {
      await mcp.call("update_text", { clipId: fromTemplate, preset: own.preset });
    });
    expect((await clip(fromTemplate)).textStyle).toEqual(own.style);
    expect(share(await look("own-style", 7.5), yellow)).toBeGreaterThan(0.005);
    await oneStep(page, mcp, "a word", async () => {
      await mcp.call("update_text", {
        clipId: title,
        parts: [{ words: [2, 2], color: "#0000ff" }],
      });
    });
    expect((await clip(title)).textParts).toEqual([{ chars: [8, 12], text: "tytuł", color: "#0000ffff" }]);
    expect(share(await look("word", 1), blue)).toBeGreaterThan(0.003);

    // All captions in one step; the second has no word times.
    const ass = join(workDir(), "mcp-karaoke.ass");
    writeFileSync(ass, KARAOKE);
    const { trackId, captions } = await mcp.call("import_subtitles", { path: ass });
    expect(captions).toBe(2);
    await oneStep(page, mcp, "captions", async () => {
      const restyle = {
        trackId,
        preset: "caption:clean",
        fontSize: 90,
        highlight: { color: "#ffd400" },
      };
      expect(await mcp.call("update_text", restyle)).toEqual({ clips: 2, withoutWordTimes: 1 });
    });
    const track = (await tracks()).find((t) => t.trackId === trackId);
    expect(track.textStyle).toMatchObject({
      fontSize: 90,
      highlight: { color: "#ffd400ff" },
    });
    for (const caption of track.clips) expect(caption).not.toHaveProperty("textStyle");
    expect(share(await look("karaoke", 10.5), yellow)).toBeGreaterThan(0.002);

    const kinds = new Set((await tracks()).flatMap((t) => t.clips).map((c) => c.kind));
    expect([...kinds]).toEqual(["text"]);

    const outputPath = join(workDir(), "mcp-texts.mp4");
    const video = { outputPath, resolution: "720p", overwrite: true, waitSec: 240 };
    expect(await mcp.call("export_video", video)).toMatchObject({ status: "done" });
    expect(share(firstFrame(outputPath, "trim=start=1"), yellow)).toBeGreaterThan(0.005);
    expect(share(firstFrame(outputPath, "trim=start=4"), blue)).toBeGreaterThan(0.01);
  } finally {
    mcp.close();
    await setConnector(page, false);
    // The styles are the user's and outlive a project: none is left for the other specs.
    await page.getByTestId("left-panel-library").filter({ visible: true }).click();
    await page.getByTestId("library-kind-text").click();
    await page.getByTestId("text-library-mine").click();
    await queueDialogs(page, { kind: "confirm", value: true });
    await page.locator('[data-testid^="text-own-style-"][data-testid$="-delete"]').first().click();
    await expect(page.locator('[data-testid^="text-own-style-"]')).toHaveCount(0);
  }
});

test("an AI client cuts to the beat and mixes the sound", async ({ page }) => {
  test.setTimeout(300_000);
  await setConnector(page, true);
  const make = (name: string, wave: string, seconds: number): string => {
    const file = join(workDir(), name);
    const source = ["-f", "lavfi", "-i", `aevalsrc='${wave}':d=${seconds}:s=48000`];
    execFileSync(FFMPEG, ["-hide_banner", "-loglevel", "error", "-y", ...source, file]);
    return file;
  };
  const song = make("mcp-song.wav", "0.7*exp(-mod(t,0.5)/0.06)*sin(2*PI*90*mod(t,0.5))", 20);
  // A tone every other second over a quiet hiss.
  const voice = make("mcp-voice.wav", "0.1*sin(2*PI*440*t)*lt(mod(t,2),1)+0.004*(random(0)*2-1)", 6);
  const mcp = new McpClient(readAppState()!.dataDir);
  const summary = () => mcp.call("get_project_summary");
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const clip = async (id: string): Promise<any> =>
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    (await summary()).tracks.flatMap((t: any) => t.clips).find((c: any) => c.clipId === id);
  try {
    await mcp.listTools();
    await mcp.call("new_project", { discardUnsaved: true, fps: 30 });
    const paths = [fixture("scene-cuts.mp4"), song, voice];
    const { added } = await mcp.call("import_media", { paths, waitSec: 60 });
    const [film, music, speech]: string[] = paths.map(
      (path) => added.find((item: { name: string }) => path.endsWith(item.name)).mediaId,
    );
    const films: string[] = [];
    for (let i = 0; i < 3; i++) films.push((await mcp.call("add_clip", { mediaId: film })).clipIds[0]);
    const drop = { placement: "drop", atSec: 0 };
    const musicClipId: string = (await mcp.call("add_clip", { mediaId: music, ...drop })).clipIds[0];

    expect(await mcp.refusal("cut_to_beats", { musicClipId, mode: "shorten" })).toContain("detect_beats");
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    let found: any;
    await oneStep(page, mcp, "beats", async () => {
      const answer = await mcp.call("detect_beats", { clipId: musicClipId, waitSec: 120 });
      expect(answer.status).toBe("done");
      found = answer.result;
    });
    expect(found.bpm).toBeCloseTo(120, 0);
    expect(found.beatsSec).toHaveLength(found.beatCount);
    expect(found.beatCount).toBeGreaterThan(10);
    expect(await mcp.call("get_beats", { clipId: musicClipId })).toEqual(found);
    expect((await clip(musicClipId)).beatCount).toBe(found.beatCount);

    await oneStep(page, mcp, "cut to the beat", async () => {
      const cut = await mcp.call("cut_to_beats", { musicClipId, mode: "shorten", every: 2 });
      expect(cut).toMatchObject({ cuts: 3, tooShort: 0 });
    });
    for (const id of films) {
      const { endSec } = await clip(id);
      const off = Math.min(...found.beatsSec.map((beat: number) => Math.abs(beat - endSec)));
      expect(off, `the cut at ${endSec} s`).toBeLessThanOrEqual(1 / 30);
    }

    // The long tone of the test media has no beat: said, and nothing changed.
    const tone = media ? join(media, "audio-song-44k-stereo-2min.mp3") : "";
    if (existsSync(tone)) {
      const long = (await mcp.call("import_media", { paths: [tone], waitSec: 60 })).added[0].mediaId;
      const clipId: string = (await mcp.call("add_clip", { mediaId: long, ...drop })).clipIds[0];
      const before = (await snapshot(page)).history.current;
      const answer = await mcp.call("detect_beats", { clipId, waitSec: 120 });
      expect(answer.result).toMatchObject({ beatCount: 0, note: expect.stringContaining("no steady beat") });
      expect((await snapshot(page)).history.current).toBe(before);
      await mcp.call("delete_clip", { clipIds: [clipId] });
    }

    const voiceId: string = (await mcp.call("add_clip", { mediaId: speech, ...drop })).clipIds[0];
    await oneStep(page, mcp, "noise", async () => {
      const answer = await mcp.call("reduce_noise", { clipIds: [voiceId], strength: 0.7, waitSec: 60 });
      expect(answer.result).toEqual({ changed: [voiceId], skipped: [] });
    });
    await oneStep(page, mcp, "voice", async () => {
      await mcp.call("enhance_voice", { clipIds: [voiceId], strength: 0.4 });
    });
    expect(await clip(voiceId)).toMatchObject({ noiseReduction: 0.7, voiceEnhancement: 0.4 });

    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const strip = async (): Promise<any> =>
      // eslint-disable-next-line @typescript-eslint/no-explicit-any
      (await summary()).tracks.find((t: any) => t.clips.some((c: any) => c.clipId === musicClipId));
    const { trackId, audio } = await strip();
    expect(audio).toBeUndefined();
    await oneStep(page, mcp, "ducking", async () => {
      const mix = { trackId, volume: 0.6, equalizer: "underVoice", ducking: "duck", duckAmountDb: 18 };
      await mcp.call("set_track_audio", mix);
    });
    expect((await strip()).audio).toMatchObject({
      volume: 0.6,
      equalizer: "underVoice",
      ducking: "duck",
      duckAmountDb: 18,
    });

    const normalized = await mcp.call("normalize_loudness", { waitSec: 240 });
    expect(Math.abs(normalized.result.integratedLufs + 14)).toBeLessThanOrEqual(1);
    const measured = await mcp.call("measure_loudness", { waitSec: 120 });
    expect(measured.result.integratedLufs).toBeCloseTo(normalized.result.integratedLufs, 0);
    expect(measured.result.truePeakDb).toBeLessThanOrEqual(-0.5);
    expect((await summary()).masterAudio.volume).not.toBe(1);
    await mcp.call("undo");
    expect(await summary()).not.toHaveProperty("masterAudio");
  } finally {
    mcp.close();
    await setConnector(page, false);
  }
});
