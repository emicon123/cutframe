/**
 * Task 0550 (design `effects.md` §2, §11): select the cut between two clips on the timeline, put a
 * cross dissolve on it from the inspector, change its duration, undo both steps. Each step is
 * checked in the model snapshot.
 */
import { FLICKS_PER_SECOND } from "../src/api.ts";
import { expect, test } from "../src/fixtures.ts";
import { fixture } from "../src/paths.ts";
import { appendToTimeline, clipBox, importMedia, mainTrack, newProject, waitForSnapshot } from "../src/ui.ts";

const SECOND = FLICKS_PER_SECOND;

test("transition on a cut: apply, change duration, undo", async ({ page }) => {
  await newProject(page);
  const file = fixture("numbered-gop.mp4"); // 2 s, video only
  await importMedia(page, [file]);
  await appendToTimeline(page, file);
  const added = await appendToTimeline(page, file);
  const [left, right] = mainTrack(added).clips;
  expect(right!.start).toBe(left!.start + left!.duration);

  // A click (no drag) on the left clip's end, next to the cut, selects the cut.
  const box = await clipBox(page, left!.id);
  await page.mouse.click(box.x + box.width - 2, box.centerY);
  await expect(page.getByTestId("inspector-transition")).toBeVisible();

  // F2.21: the cross dissolve from the inspector's package grid.
  await page.getByTestId("inspector-transition-package-cross-dissolve").click();
  const applied = await waitForSnapshot(
    page,
    (s) => mainTrack(s).clips[0]?.transition?.effect.id === "cross-dissolve",
    "transition applied",
  );
  const initial = mainTrack(applied).clips[0]!.transition!.duration;
  expect(initial).toBeGreaterThan(0);
  await expect(page.getByTestId("inspector-transition-name")).toBeVisible();

  // F2.24: one second, typed (one commit, whole frames).
  const duration = page.getByTestId("inspector-transition-duration");
  await duration.fill("1");
  await duration.press("Enter");
  const longer = await waitForSnapshot(
    page,
    (s) => mainTrack(s).clips[0]?.transition?.duration === SECOND,
    "duration set",
  );
  expect(longer.history.current).toBe(applied.history.current + 1);

  // Undo the duration, then the transition.
  await page.getByTestId("action-undo").click();
  await waitForSnapshot(
    page,
    (s) => mainTrack(s).clips[0]?.transition?.duration === initial,
    "undo restores the duration",
  );
  await page.getByTestId("action-undo").click();
  await waitForSnapshot(page, (s) => (mainTrack(s).clips[0]?.transition ?? null) === null, "undo removes it");
});
