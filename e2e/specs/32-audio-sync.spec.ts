/**
 * Sync by audio (F3.58, design `audio-sync.md`): a recorder that ran 4 s before the camera is moved
 * to where both hear the same, in one undo step.
 */
import { execFileSync } from "node:child_process";
import { join } from "node:path";

import { FLICKS_PER_SECOND } from "../src/api.ts";
import { expect, test, workDir } from "../src/fixtures.ts";
import { FFMPEG } from "../src/paths.ts";
import {
  allClips,
  appendToTimeline,
  clickClip,
  importMedia,
  mainTrack,
  menu,
  newProject,
  waitForSnapshot,
} from "../src/ui.ts";

const S = FLICKS_PER_SECOND;

/** 16 s of hisses that never repeat, and a film whose sound is a quiet copy of it from 4 s on. */
function recordings(): { recorder: string; camera: string } {
  const [recorder, camera] = [
    join(workDir(), "recorder.wav"),
    join(workDir(), "camera.mp4"),
  ];
  const run = (...args: string[]) =>
    execFileSync(FFMPEG, ["-hide_banner", "-loglevel", "error", "-y", ...args]);
  const hiss = "(random(0)-0.5)*(0.1+abs(sin(5*t)*sin(0.7*t*t)))";
  run("-f", "lavfi", "-i", `aevalsrc='${hiss}':d=16:s=48000`, recorder);
  const picture = ["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=8"];
  const sound = ["-ss", "4", "-t", "8", "-i", recorder, "-af", "volume=0.3"];
  run(
    ...picture,
    ...sound,
    "-c:v",
    "mpeg4",
    "-c:a",
    "aac",
    "-shortest",
    camera,
  );
  return { recorder, camera };
}

test("a recorder is synced with the camera by their sound", async ({
  page,
}) => {
  await newProject(page);
  const { recorder, camera } = recordings();
  await importMedia(page, [recorder, camera]);
  await appendToTimeline(page, camera);
  const before = await appendToTimeline(page, recorder);
  const film = mainTrack(before).clips[0]!;
  const voice = allClips(before).find((clip) => clip.id !== film.id)!;
  expect(voice.duration).toBeGreaterThan(15.9 * S);

  await clickClip(page, film.id);
  await clickClip(page, voice.id, ["Control"]);
  await menu(page, "edit", "sync-by-audio");
  // What the recorder heard before the camera ran lies before the timeline: 4 s are cut off.
  const synced = await waitForSnapshot(
    page,
    (s) => allClips(s).find((clip) => clip.id === voice.id)!.duration < 13 * S,
    "the recorder is in sync",
  );
  const moved = allClips(synced).find((clip) => clip.id === voice.id)!;
  expect(moved.start).toBe(0);
  // An encoder may delay the sound of the film a little: within one frame.
  expect(Math.abs(voice.duration - moved.duration - 4 * S)).toBeLessThan(
    S / 30,
  );
  expect(mainTrack(synced).clips[0]).toEqual(film);

  await page.getByTestId("action-undo").click();
  await waitForSnapshot(
    page,
    (s) =>
      allClips(s).find((clip) => clip.id === voice.id)!.duration ===
      voice.duration,
    "one undo brings the recorder back",
  );
});
