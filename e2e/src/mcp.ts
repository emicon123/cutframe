/**
 * An AI client for the specs: starts `cutframe --mcp` as an MCP host does and calls tools over
 * stdio, and the scripted edit of task 0920 made with nothing but tools.
 */
import { type ChildProcess, spawn } from "node:child_process";
import { existsSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";

import { expect } from "@playwright/test";

import { APP_EXE } from "./paths.ts";

type Json = Record<string, unknown>;
type Reply = { result?: Json; error?: { message: string } };
type Content = { type: "text"; text: string } | { type: "image"; data: string; mimeType: string };

export type McpTool = { name: string; inputSchema: Json };

export class McpClient {
  private readonly child: ChildProcess;
  private readonly waiting = new Map<
    number,
    { resolve: (reply: Reply) => void; reject: (e: Error) => void }
  >();
  private nextId = 1;

  /**
   * `dataDir`: `CUTFRAME_DATA_DIR` of the running app, where its session file is. `command`: another
   * way to start the server, such as one read from a client's settings.
   */
  constructor(dataDir: string, command?: [string, ...string[]]) {
    // The standalone server of the `.mcpb` bundle, to run the same spec through it.
    const bundled = process.env.CUTFRAME_E2E_MCP_EXE;
    const [exe, ...args] = command ?? (bundled ? [bundled] : [APP_EXE, "--mcp"]);
    this.child = spawn(exe, args, {
      env: { ...process.env, CUTFRAME_DATA_DIR: dataDir },
      stdio: ["pipe", "pipe", "ignore"],
    });
    createInterface({ input: this.child.stdout! }).on("line", (line) => {
      const reply = JSON.parse(line) as Reply & { id: number };
      this.waiting.get(reply.id)?.resolve(reply);
      this.waiting.delete(reply.id);
    });
    const fail = (reason: string) => {
      for (const { reject } of this.waiting.values()) reject(new Error(`cutframe --mcp ${reason}`));
      this.waiting.clear();
    };
    this.child.on("error", (error) => fail(error.message));
    this.child.on("exit", (code) => fail(`exited with ${code}`));
  }

  private async request(method: string, params: Json): Promise<Json> {
    const id = this.nextId++;
    const reply = await new Promise<Reply>((resolve, reject) => {
      this.waiting.set(id, { resolve, reject });
      this.child.stdin!.write(`${JSON.stringify({ jsonrpc: "2.0", id, method, params })}\n`);
    });
    if (reply.error) throw new Error(`${method}: ${reply.error.message}`);
    return reply.result!;
  }

  async listTools(): Promise<McpTool[]> {
    await this.request("initialize", { protocolVersion: "2025-06-18", capabilities: {} });
    return (await this.request("tools/list", {})).tools as McpTool[];
  }

  private async content(name: string, args: Json): Promise<{ error: boolean; content: Content[] }> {
    const result = await this.request("tools/call", { name, arguments: args });
    return { error: result.isError === true, content: result.content as Content[] };
  }

  /** Calls a tool and parses its JSON answer; a tool error is thrown. */
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  async call(name: string, args: Json = {}): Promise<any> {
    const { error, content } = await this.content(name, args);
    const text = content.map((item) => (item.type === "text" ? item.text : "")).join("");
    if (error) throw new Error(`${name}: ${text}`);
    return JSON.parse(text);
  }

  /** The message of a call that has to fail. */
  async refusal(name: string, args: Json = {}): Promise<string> {
    const { error, content } = await this.content(name, args);
    const text = content.map((item) => (item.type === "text" ? item.text : "")).join("");
    if (!error) throw new Error(`${name} should have failed: ${text}`);
    return text;
  }

  /** A `capture_frame_at` picture as PNG. */
  async frame(atSec: number): Promise<Buffer> {
    const { error, content } = await this.content("capture_frame_at", { atSec, maxWidth: 640 });
    const image = content.find((item) => item.type === "image");
    if (error || image?.type !== "image")
      throw new Error(`no frame at ${atSec} s: ${JSON.stringify(content)}`);
    return Buffer.from(image.data, "base64");
  }

  /** The picture and the description of a tool that looks (`capture_media_frames`, a sheet). */
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  async look(name: string, args: Json): Promise<{ picture: Buffer; about: any }> {
    const { error, content } = await this.content(name, args);
    const image = content.find((item) => item.type === "image");
    const text = content.find((item) => item.type === "text");
    if (error || image?.type !== "image" || text?.type !== "text")
      throw new Error(`${name}: ${JSON.stringify(content).slice(0, 500)}`);
    return { picture: Buffer.from(image.data, "base64"), about: JSON.parse(text.text) };
  }

  close(): void {
    this.child.stdin!.end();
    this.child.kill();
  }
}

export type McpEdit = {
  projectPath: string;
  exportPath: string;
  /** The export of a range, and how many frames it has to have. */
  part: { path: string; frames: number };
  srtPath: string;
  durationSec: number;
  /** Frames taken on the way, by name. */
  frames: Record<string, Buffer>;
};

/**
 * Import two films, cut, dissolve, zoom, animate, mute, add a shape, an adjustment layer, a title
 * and subtitles, write the YouTube texts, save, export and open again, as the client of task 0920. Each edit has to show up
 * in `get_project_summary`. `edit` runs one step; the caller may check undo around it.
 */
export async function editThroughMcp(
  mcp: McpClient,
  films: [string, string],
  outDir: string,
  edit: (name: string, step: () => Promise<void>) => Promise<void> = (_, step) => step(),
): Promise<McpEdit> {
  const frames: Record<string, Buffer> = {};
  const summary = () => mcp.call("get_project_summary");
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const clip = async (id: string): Promise<any> =>
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    (await summary()).tracks.flatMap((track: any) => track.clips).find((c: any) => c.clipId === id);

  await mcp.call("new_project", { name: "Made by AI", preset: "16:9", fps: 30, discardUnsaved: true });

  const { added } = await mcp.call("import_media", { paths: films, waitSec: 120 });
  expect(added).toHaveLength(2);
  const ids: string[] = [];
  for (const { mediaId } of added) ids.push(...(await mcp.call("add_clip", { mediaId })).clipIds);
  const [first, second] = ids as [string, string];
  const half = (await clip(first)).durationSec / 2;

  let right = "";
  await edit("cut", async () => {
    right = (await mcp.call("split_clip", { atSec: half, clipIds: [first] })).newClipIds[0];
  });
  // The rest of the first film goes, and the second one closes up to the cut.
  await edit("delete", async () => void (await mcp.call("delete_clip", { clipIds: [right], ripple: true })));
  const { startSec: cut, endSec: end } = await clip(second);

  const { transitions } = await mcp.call("list_transitions");
  expect(transitions.map((t: { effectId: string }) => t.effectId)).toContain("cross-dissolve");
  await edit("dissolve", async () => {
    const answer = await mcp.call("set_transition", {
      clipIds: [first, second],
      effectId: "cross-dissolve",
      durationSec: 0.2,
    });
    expect(answer.applied.map((a: { clipId: string }) => a.clipId)).toEqual([first]);
    expect(answer.skipped).toEqual([second]);
  });
  expect((await clip(first)).transition).toMatchObject({ effectId: "cross-dissolve", durationSec: 0.2 });

  frames.before = await mcp.frame(end - 0.05);
  await edit("zoom from", async () => {
    await mcp.call("set_clip_property", {
      clipIds: [second],
      scale: 1,
      positionX: 0,
      atSec: cut,
      easing: "easeInOut",
    });
  });
  await edit("zoom to", async () => {
    await mcp.call("set_clip_property", { clipIds: [second], scale: 1.6, positionX: 0.15, atSec: end });
  });
  const zoomed = await clip(second);
  // A new keyframe takes the curve of the one before it, as in the editor.
  expect(zoomed.keyframes.scale).toEqual([
    { atSec: cut, scale: 1, easing: "easeInOut" },
    { atSec: expect.closeTo(end, 1), scale: 1.6, easing: "easeInOut" },
  ]);
  expect(zoomed.keyframes.position).toHaveLength(2);
  frames.zoomed = await mcp.frame(end - 0.05);
  expect(frames.zoomed.equals(frames.before)).toBe(false);

  await edit("animation in", async () => {
    await mcp.call("set_clip_animation", {
      clipIds: [first],
      slot: "in",
      effectId: "fade-in",
      durationSec: 0.2,
    });
  });
  await edit("animation out", async () => {
    await mcp.call("set_clip_animation", {
      clipIds: [second],
      slot: "out",
      effectId: "fade-out",
      durationSec: 0.2,
    });
  });
  expect((await clip(first)).animations.in).toEqual({ effectId: "fade-in", durationSec: 0.2 });

  const main = (await summary()).tracks.find((track: { main: boolean }) => track.main);
  await edit("mute", async () => {
    await mcp.call("set_track_flag", { trackId: main.trackId, flag: "muted", value: true });
  });

  // At the top, clear of the subtitles.
  let shape = "";
  await edit("shape", async () => {
    const args = { shape: "rectangle", startSec: 0, durationSec: cut, fill: "#ffcc00", positionY: -0.35 };
    shape = (await mcp.call("add_shape", { ...args, width: 0.8, height: 0.08, cornerRadius: 0.5 })).clipId;
  });
  expect((await clip(shape)).shape).toMatchObject({ shape: "rectangle", width: 0.8, fill: "#ffcc00ff" });
  await edit("title", async () => {
    const args = { content: "Zażółć gęślą jaźń", startSec: 0, durationSec: cut, color: "#101010" };
    await mcp.call("add_text", { ...args, fontSize: 64, positionY: -0.35 });
  });
  await edit("adjustment layer", async () => {
    await mcp.call("add_adjustment_layer", {
      effectId: "mono-classic",
      startSec: cut,
      durationSec: end - cut,
    });
  });

  const srt = join(outDir, "mcp-in.srt");
  writeFileSync(
    srt,
    "1\n00:00:00,100 --> 00:00:00,500\nPierwszy napis\n\n2\n00:00:00,600 --> 00:00:00,900\nDrugi\n",
  );
  await edit("subtitles", async () => {
    expect(await mcp.call("import_subtitles", { path: srt })).toMatchObject({ captions: 2, skipped: 0 });
  });
  frames.titles = await mcp.frame(0.3);
  frames.mono = await mcp.frame((cut + end) / 2);

  await edit("video details", async () => {
    const answer = await mcp.call("set_project_metadata", {
      title: "Zrobione przez AI",
      description: "Krótki film.",
      hashtags: ["#wideo", "test"],
      chapters: [{ startSec: 0, title: "Początek" }],
    });
    expect(answer.uploadText).toBe("Krótki film.\n\n00:00 Początek\n\n#wideo #test");
    expect(answer.issues.length).toBeGreaterThan(0);
  });

  // The moments of task 1000: marked, read and exported on their own.
  const partEnd = Math.floor(cut * 30) / 30;
  await edit("markers", async () => {
    await mcp.call("add_markers", {
      markers: [
        { atSec: partEnd, label: "Short 1 end", color: "#22c55e" },
        { atSec: 0, label: "Short 1", color: "#22c55e" },
      ],
    });
  });
  const { markers } = await mcp.call("list_markers");
  expect(markers.map((m: { label: string }) => m.label)).toEqual(["Short 1", "Short 1 end"]);
  expect(await mcp.refusal("add_markers", { markers: [{ atSec: end + 5, label: "x" }] })).toContain(
    "outside the timeline",
  );
  await edit("clear a marker", async () => {
    const answer = await mcp.call("clear_markers", { markerIds: [markers[1].markerId] });
    expect(answer).toMatchObject({ removed: 1, markerCount: 1 });
  });
  const { segments: lines } = await mcp.call("get_transcript", { startSec: 0.55, endSec: 0.95 });
  expect(lines).toContainEqual(expect.objectContaining({ line: 2, text: "Drugi", trackKind: "caption" }));

  const srtPath = join(outDir, "mcp-out.srt");
  await mcp.call("export_subtitles", { path: srtPath, overwrite: true });
  expect(await mcp.refusal("export_subtitles", { path: srtPath })).toContain("overwrite");
  expect(await mcp.refusal("remove_media", { mediaIds: [added[0].mediaId] })).toContain("used by");
  // Unsaved work is never thrown away without saying so.
  expect(await mcp.refusal("new_project")).toContain("discardUnsaved");
  expect(await mcp.refusal("save_project")).toContain("save_project_as");

  const saved = await mcp.call("save_project_as", { path: join(outDir, "mcp-edit"), overwrite: true });
  expect(saved).toMatchObject({ name: "Made by AI", dirty: false });
  expect(existsSync(saved.filePath)).toBe(true);
  await mcp.call("save_project");

  const exportVideo = async (args: Json) => {
    let done = await mcp.call("export_video", {
      resolution: "720p",
      overwrite: true,
      waitSec: 240,
      ...args,
    });
    for (let i = 0; done.status === "running" && i < 5; i++) {
      await new Promise((resolve) => setTimeout(resolve, 2000));
      done = { ...done, ...(await mcp.call("get_job_status", { jobId: done.jobId })) };
    }
    expect(done).toMatchObject({ status: "done" });
  };
  const exportPath = join(outDir, "mcp-export.mp4");
  await exportVideo({ outputPath: exportPath });
  const partPath = join(outDir, "mcp-part.mp4");
  await exportVideo({ outputPath: partPath, rangeStartSec: 0, rangeEndSec: partEnd });
  expect(
    await mcp.refusal("export_video", { outputPath: partPath, overwrite: true, rangeStartSec: end + 5 }),
  ).toContain("rangeStartSec");

  const before = await summary();
  await mcp.call("new_project", { name: "Next" });
  expect((await summary()).mediaCount).toBe(0);
  await mcp.call("open_project", { path: saved.filePath });
  const reopened = await summary();
  expect(reopened.tracks).toEqual(before.tracks);
  expect(reopened.metadata).toEqual(before.metadata);
  expect(reopened.metadata.hashtags).toEqual(["wideo", "test"]);
  return {
    projectPath: saved.filePath,
    exportPath,
    part: { path: partPath, frames: Math.round(partEnd * 30) },
    srtPath,
    durationSec: reopened.durationSec,
    frames,
  };
}
