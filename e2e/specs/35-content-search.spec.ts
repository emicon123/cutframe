/**
 * Search by content (F4.22, design `content-search.md` §7), as far as it goes without the model: the
 * mode asks before it downloads anything, and the search by name works as before.
 */
import { expect, test } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import { importMedia, newProject } from "../src/ui.ts";

test("search by content offers its model and downloads nothing by itself", async ({ page }) => {
  await newProject(page);
  await importMedia(page, [fixture("face-pan-2s.mkv")]);
  const bin = page.getByTestId("media-bin");
  await expect(bin.getByRole("option")).toHaveCount(1);

  await page.getByTestId("media-search-content").click();
  await expect(page.getByTestId("content-download")).toBeVisible();
  await expect(bin.getByRole("option")).toHaveCount(0);
  await bin.getByRole("searchbox").fill("portrait");
  await expect(page.getByTestId("content-download")).toBeVisible();
  await expect(page.getByTestId("content-job")).toHaveCount(0);

  // By name the same words find nothing, and part of the file name finds the file.
  await page.getByTestId("media-search-content").click();
  await expect(bin.getByRole("option")).toHaveCount(0);
  await bin.getByRole("searchbox").fill("face-pan");
  await expect(bin.getByRole("option")).toHaveCount(1);
});
