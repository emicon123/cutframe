/**
 * Task 0590 (design `text-advanced.md` §9, e2e): rich text in the docked editor (Ctrl+B and a
 * colour on one word, undo/redo), a Library style, the curve slider, an own style saved and
 * deleted, a typewriter reveal from the Library, every template once, then save, reopen and a
 * short export. Checked in the model snapshot; the preview readback only has to show the title.
 */
import { existsSync } from "node:fs";
import { join } from "node:path";

import type { ClipSnapshot, ProjectSnapshot } from "../src/api.ts";
import { expect, test, workDir } from "../src/fixtures.ts";
import { ffprobe } from "../src/ffprobe.ts";
import { litShare, readPreview, savePreview } from "../src/preview.ts";
import {
  allClips,
  goHome,
  menu,
  newProject,
  queueDialogs,
  snapshot,
  waitForSnapshot,
  exportDone,
} from "../src/ui.ts";

type Span = { start: number; end: number; style: { [key: string]: unknown } };
type TextSource = {
  kind: "text";
  content: string;
  style: { font: { family: string }; curve: number };
  spans?: Span[];
};

const titles = (s: ProjectSnapshot) => allClips(s).filter((c) => c.source.kind === "text");
const byId = (s: ProjectSnapshot, id: string) => allClips(s).find((c) => c.id === id);
const sourceOf = (clip: ClipSnapshot | undefined) => clip?.source as TextSource | undefined;
const spansOf = (s: ProjectSnapshot, id: string) => sourceOf(byId(s, id))?.spans ?? [];

/** Six of the 13 bundled templates (`crates/app-core/src/text/library.json`). */
const TEMPLATES = ["bigTitle", "lowerThird", "subscribe", "typewriter", "neonSign", "arcBadge"];

test("rich text, curve, styles, templates and a typewriter survive save and export", async ({
  page,
}, testInfo) => {
  test.setTimeout(300_000);
  await newProject(page);

  // ── F2.14: a title, "world" bold and red in the docked editor ──
  await page.getByTestId("action-add-text").click();
  const input = page.getByTestId("text-edit-dock-input");
  await expect(input).toBeFocused();
  await page.keyboard.type("Hello world");
  await expect(page.getByTestId("text-format-bold")).toBeDisabled();
  for (let i = 0; i < 5; i++) await page.keyboard.press("Shift+ArrowLeft");
  await expect(page.getByTestId("text-format-bold")).toBeEnabled();
  await page.keyboard.press("Control+b");
  const bold = await waitForSnapshot(
    page,
    (s) => titles(s).some((c) => (sourceOf(c)?.spans ?? []).some((sp) => sp.style.weight === 700)),
    "the selected word is bold",
  );
  const title = titles(bold)[0]!;
  expect(sourceOf(title)?.content).toBe("Hello world");
  expect(spansOf(bold, title.id)).toEqual([{ start: 6, end: 11, style: { weight: 700 } }]);
  await expect(page.getByTestId("text-format-bold")).toHaveAttribute("aria-pressed", "true");

  await page.getByTestId("text-format-color").fill("#ff0000");
  const red = await waitForSnapshot(
    page,
    (s) => spansOf(s, title.id).some((sp) => sp.style.color === "#ff0000ff"),
    "the selected word is red",
  );
  await expect(page.getByTestId("text-edit-dock")).toBeVisible();
  const frame = await readPreview(page);
  await savePreview(testInfo, "14-rich-text", frame);
  expect(litShare(frame), "the title is drawn").toBeGreaterThan(0.002);

  // Undo takes the colour away, redo brings it back.
  await page.getByTestId("action-undo").click();
  await waitForSnapshot(
    page,
    (s) => s.history.current < red.history.current && !spansOf(s, title.id).some((sp) => sp.style.color),
    "undo removes the colour",
  );
  await page.getByTestId("action-redo").click();
  await waitForSnapshot(
    page,
    (s) => spansOf(s, title.id).some((sp) => sp.style.color === "#ff0000ff"),
    "redo restores the colour",
  );

  // ── F2.16: a Library style on the selected title ──
  // Every left-panel view renders the tab row; only the shown one is visible.
  await page.getByTestId("left-panel-library").filter({ visible: true }).click();
  await page.getByTestId("library-kind-text").click();
  await page.getByTestId("text-library-styles").click();
  await page.getByTestId("text-style-yellowPop").click();
  await waitForSnapshot(
    page,
    (s) => sourceOf(byId(s, title.id))?.style.font.family === "Anton",
    "the Yellow pop style applied",
  );
  // A style keeps the rich-text spans.
  expect(spansOf(await snapshot(page), title.id)).toHaveLength(1);

  // ── F2.15: curve ──
  const curve = page.getByTestId("inspector-text-curve");
  await curve.fill("40");
  await curve.press("Enter");
  await waitForSnapshot(
    page,
    (s) => Math.abs((sourceOf(byId(s, title.id))?.style.curve ?? 0) - 0.4) < 1e-6,
    "curve 40 %",
  );
  await savePreview(testInfo, "14-curve", await readPreview(page));

  // ── F2.17: save the style as an own style, then delete it ──
  await page.getByTestId("inspector-text-save-style").click();
  await page.getByTestId("save-text-style-name").fill("E2E style");
  await page.getByTestId("save-text-style-confirm").click();
  await page.getByTestId("text-library-mine").click();
  const ownTiles = page.locator('[data-testid^="text-own-style-"]:not([data-testid$="-delete"])');
  await expect(ownTiles).toHaveCount(1);
  await queueDialogs(page, { kind: "confirm", value: true });
  await page.locator('[data-testid^="text-own-style-"][data-testid$="-delete"]').click();
  await expect(ownTiles).toHaveCount(0);

  // ── F2.20: the typewriter reveal from the Library's Animation tab ──
  await page.getByTestId("library-kind-animation").click();
  await page.getByTestId("library-tile-typewriter").click();
  await waitForSnapshot(
    page,
    (s) => byId(s, title.id)?.animations?.in?.effect.id === "typewriter",
    "typewriter on the title",
  );

  // ── F2.19: every template once ──
  await page.getByTestId("library-kind-text").click();
  await page.getByTestId("text-library-templates").click();
  for (const [index, id] of TEMPLATES.entries()) {
    await page.getByTestId(`text-template-${id}`).click();
    await waitForSnapshot(page, (s) => titles(s).length === index + 2, `template ${id} added`);
  }
  const added = titles(await snapshot(page)).filter((c) => c.id !== title.id);
  const typewriter = added.find((c) => c.animations?.in?.effect.id === "typewriter");
  expect(typewriter, "the Typewriter template has its reveal").toBeDefined();
  expect(typewriter?.animations?.out?.effect.id).toBe("fade-out");
  expect(
    added.some((c) => c.animations?.combo?.effect.id === "pulse"),
    "the Subscribe template pulses",
  ).toBe(true);
  expect(added.some((c) => Math.abs((sourceOf(c)?.style.curve ?? 0) - 0.45) < 1e-6)).toBe(true);

  // ── Save and reopen: spans, curve and animations come back ──
  const file = join(workDir(), "text-advanced.cutframe");
  await queueDialogs(page, { kind: "save", value: file });
  await menu(page, "file", "save");
  const saved = await waitForSnapshot(page, (s) => s.filePath === file && !s.dirty, "saved");
  await goHome(page);
  const card = page.locator(`[data-testid="recent-project"][data-path="${file.replaceAll("\\", "\\\\")}"]`);
  await card.click();
  const reopened = await waitForSnapshot(page, (s) => s.filePath === file, "reopened");
  expect(titles(reopened)).toHaveLength(titles(saved).length);
  expect(spansOf(reopened, title.id)).toEqual(spansOf(saved, title.id));
  expect(sourceOf(byId(reopened, title.id))?.style.curve).toBeCloseTo(0.4, 6);
  expect(byId(reopened, title.id)?.animations?.in?.effect.id).toBe("typewriter");

  // ── Export: the titles render through the same plan ──
  await page.getByTestId("action-export").click();
  await expect(page.getByTestId("export-dialog")).toBeVisible();
  await page.getByTestId("export-target-video").click();
  await page.getByTestId("export-file-name").fill("e2e-text-advanced");
  await page.getByTestId("export-folder").fill(workDir());
  if (!(await page.getByTestId("export-resolution").isVisible()))
    await page.getByTestId("export-custom-toggle").click();
  await page.getByTestId("export-resolution").selectOption("p1080");
  await page.getByTestId("export-codec").selectOption("h264");
  await page.getByTestId("export-start").click();
  const done = exportDone(page, "e2e-text-advanced");
  await expect(done).toBeVisible({ timeout: 240_000 });
  const path = (await done.getAttribute("data-path"))!;
  expect(existsSync(path)).toBe(true);
  const probe = ffprobe(path);
  const video = probe.streams.filter((s) => s.codec_type === "video");
  expect(video[0]).toMatchObject({ codec_name: "h264", width: 1920, height: 1080 });
  expect(Number(probe.format.duration)).toBeGreaterThan(2.5);
});
