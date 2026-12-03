/**
 * Scenario 5 (design `e2e-testing.md` §5): add a title, edit its text and style; the preview
 * readback shows it.
 */
import type { ClipSnapshot } from "../src/api.ts";
import { expect, test } from "../src/fixtures.ts";
import { litShare, meanLitColor, readPreview, savePreview } from "../src/preview.ts";
import { allClips, newProject, snapshot, waitForSnapshot } from "../src/ui.ts";

const TEXT = "E2E TITLE";

const title = (clips: ClipSnapshot[]) => clips.find((c) => c.source.kind === "text");

test("a title is added, edited and styled, and shows in the preview", async ({ page }, testInfo) => {
  await newProject(page);
  const empty = await readPreview(page);
  await savePreview(testInfo, "05-text-empty", empty);
  expect(litShare(empty)).toBeLessThan(0.001);

  // Add a title at the playhead; the docked editor opens with the placeholder selected.
  await page.getByTestId("action-add-text").click();
  const input = page.getByTestId("text-edit-dock-input");
  await expect(input).toBeFocused();
  await page.keyboard.type(TEXT);
  await page.keyboard.press("Control+Enter");
  await expect(page.getByTestId("text-edit-dock")).toBeHidden();
  const added = await waitForSnapshot(
    page,
    (s) => JSON.stringify(title(allClips(s))?.source ?? null).includes(TEXT),
    "the title holds the typed text",
  );
  const plainFrame = await readPreview(page);
  await savePreview(testInfo, "05-text-plain", plainFrame);
  const plain = litShare(plainFrame);
  expect(plain, "the title is drawn").toBeGreaterThan(0.002);
  expect(litShare(plainFrame, 0, 0, 0.2, 0.2), "nothing in the corner").toBeLessThan(0.001);

  // Bold, then a larger size: more lit pixels each time.
  await page.getByTestId("inspector-text-bold").click();
  const bold = await waitForSnapshot(
    page,
    (s) => s.history.current > added.history.current,
    "bold committed",
  );
  const boldFrame = await readPreview(page);
  await savePreview(testInfo, "05-text-bold", boldFrame);
  expect(litShare(boldFrame)).toBeGreaterThan(plain * 1.05);

  const size = page.getByTestId("inspector-text-size");
  const current = Number((await size.inputValue()).replace(",", "."));
  await size.fill(String(Math.round(current * 2)));
  await size.press("Enter");
  const bigger = await waitForSnapshot(
    page,
    (s) => s.history.current > bold.history.current,
    "size committed",
  );
  const bigFrame = await readPreview(page);
  await savePreview(testInfo, "05-text-size", bigFrame);
  expect(litShare(bigFrame)).toBeGreaterThan(litShare(boldFrame) * 2.5);

  // Red fill.
  const fill = page.getByTestId("inspector-text-fill-color");
  await fill.fill("#FF0000");
  await fill.press("Enter");
  await waitForSnapshot(page, (s) => s.history.current > bigger.history.current, "fill committed");
  const redFrame = await readPreview(page);
  await savePreview(testInfo, "05-text-red", redFrame);
  const red = meanLitColor(redFrame);
  expect(red.r, JSON.stringify(red)).toBeGreaterThan(150);
  expect(red.g).toBeLessThan(80);
  expect(red.b).toBeLessThan(80);

  const style = JSON.stringify(title(allClips(await snapshot(page)))!.source);
  testInfo.annotations.push({ type: "title source", description: style });
});
