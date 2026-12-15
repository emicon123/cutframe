/**
 * Chroma key picker (F2.66, design `compositing.md` §4): with the key on, "Pick" in the inspector
 * arms the eyedropper and a click on the preview picture sets the key to the colour under it.
 */
import { expect, test } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import { appendToTimeline, clickClip, importMedia, mainTrack, newProject, waitForSnapshot } from "../src/ui.ts";

test("the eyedropper sets the key to the colour clicked in the preview", async ({ page }) => {
  await newProject(page);
  const file = fixture("h264-aac.mp4");
  await importMedia(page, [file]);
  const added = await appendToTimeline(page, file);
  const clip = mainTrack(added).clips[0]!;
  await clickClip(page, clip.id);

  await page.getByTestId("inspector-chroma-enable").click();
  const chroma = (s: Awaited<ReturnType<typeof newProject>>) =>
    mainTrack(s).clips[0]?.effects?.find((e) => e.effect.id === "chroma-key");
  // The key is stored once it differs from the effect's default.
  const keyOf = (s: Awaited<ReturnType<typeof newProject>>) => chroma(s)?.params.key?.value;
  const on = await waitForSnapshot(page, (s) => chroma(s) !== undefined, "chroma key applied");
  const before = keyOf(on);

  await page.getByTestId("inspector-chroma-pick").click();
  await expect(page.getByTestId("inspector-chroma-pick")).toHaveAttribute("aria-pressed", "true");
  const area = await page.getByTestId("preview-area").locator("> div.relative").boundingBox();
  if (!area) throw new Error("no preview picture");
  // testsrc2 is far from the default green anywhere in the picture.
  // Through CDP, like every spec: this checks the picker, not the native preview's input path.
  await page.mouse.click(area.x + area.width * 0.5, area.y + area.height * 0.3);

  await waitForSnapshot(page, (s) => keyOf(s) !== before, "key picked");
  await expect(page.getByTestId("inspector-chroma-pick")).toHaveAttribute("aria-pressed", "false");
});
