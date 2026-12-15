/**
 * Task 0540 (design `effects.md` "Task 0540 decisions" §K, e2e): apply a filter in the inspector,
 * change one adjust slider, add an adjustment layer and toggle the before/after compare; the
 * preview readback shows the filter, and the compare split shows the original on the left.
 */
import { expect, test } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import { type Frame, readDrawnPreview, readPreview, savePreview } from "../src/preview.ts";
import {
  allClips,
  appendToTimeline,
  clickClip,
  importMedia,
  mainTrack,
  newProject,
  waitForSnapshot,
} from "../src/ui.ts";

/** Mean colourfulness (max - min channel) of the lit pixels in a horizontal band of the frame. */
function chroma(frame: Frame, x0: number, x1: number): number {
  let sum = 0;
  let n = 0;
  for (let y = 0; y < frame.height; y++) {
    for (let x = Math.floor(x0 * frame.width); x < Math.ceil(x1 * frame.width); x++) {
      const i = (y * frame.width + x) * 4;
      const [r, g, b] = [frame.rgba[i] ?? 0, frame.rgba[i + 1] ?? 0, frame.rgba[i + 2] ?? 0];
      if (Math.max(r, g, b) <= 24) continue;
      sum += Math.max(r, g, b) - Math.min(r, g, b);
      n++;
    }
  }
  return n === 0 ? 0 : sum / n;
}

test("filter, adjust slider, adjustment layer and before/after compare", async ({ page }, testInfo) => {
  await newProject(page);
  const file = fixture("h264-aac.mp4"); // colourful testsrc2
  await importMedia(page, [file]);
  const added = await appendToTimeline(page, file);
  const clip = mainTrack(added).clips[0]!;
  const before = await readDrawnPreview(page);
  expect(chroma(before, 0, 1), "testsrc2 is colourful").toBeGreaterThan(40);

  // F2.28: a black-and-white filter from the inspector's Filter tab.
  await clickClip(page, clip.id);
  await page.getByTestId("inspector-filter-mono-classic").click();
  const filtered = await waitForSnapshot(
    page,
    (s) => mainTrack(s).clips[0]?.effects?.some((e) => e.effect.id === "mono-classic") === true,
    "filter applied",
  );
  const mono = await readPreview(page);
  await savePreview(testInfo, "09-filter-mono", mono);
  expect(chroma(mono, 0, 1), "black and white").toBeLessThan(8);

  // F2.29: one adjust slider, typed (one commit).
  const exposure = page.getByTestId("inspector-adjust-exposure");
  await exposure.fill("50");
  await exposure.press("Enter");
  await waitForSnapshot(
    page,
    (s) =>
      mainTrack(s).clips[0]?.effects?.some(
        (e) => e.effect.id === "adjust" && e.params.exposure?.value === 0.5,
      ) === true,
    "exposure set",
  );

  // F2.37: the left half shows the frame without looks, the right half with them.
  await page.getByTestId("action-compare").click();
  await expect(page.getByTestId("action-compare")).toHaveAttribute("aria-pressed", "true");
  await expect
    .poll(async () => {
      const split = await readPreview(page);
      return chroma(split, 0.3, 0.48) - chroma(split, 0.52, 0.7);
    })
    .toBeGreaterThan(30);
  await savePreview(testInfo, "09-compare", await readPreview(page));
  await page.getByTestId("action-compare").click();
  await expect(page.getByTestId("action-compare")).toHaveAttribute("aria-pressed", "false");

  // F2.34: an adjustment layer at the playhead, on a new adjustment track.
  await page.getByTestId("action-add-adjustment-layer").click();
  const layered = await waitForSnapshot(
    page,
    (s) => s.project.tracks.some((track) => track.kind === "adjustment" && track.clips.length === 1),
    "adjustment layer added",
  );
  const layer = allClips(layered).find((c) => c.source.kind === "adjustment")!;
  expect(layer.effects?.map((e) => e.effect.id)).toEqual(["adjust"]);
  expect(layered.history.current).toBeGreaterThan(filtered.history.current);
});
