import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";

import { describe, expect, it } from "vitest";

import type { TextStyle } from "@/bindings";

import { DEFAULT_TEXT_STYLE, TEXT_PRESETS, TEXT_TEMPLATES } from "./presets";
import { TEXT_RANGES } from "./textStyle";

/** The font families shipped with the app (`fonts/`). */
const BUNDLED_FAMILIES = ["Anton", "Bebas Neue", "Lobster", "Montserrat", "Noto Sans"];

/** Every key path of a plain value, sorted: two styles with the same paths have the same shape. */
function shape(value: unknown, prefix = ""): string[] {
  if (value === null || typeof value !== "object") return [prefix];
  return Object.entries(value)
    .flatMap(([key, child]) => shape(child, prefix ? `${prefix}.${key}` : key))
    .sort();
}

const inRange = (value: number | null, [min, max]: readonly [number, number]) =>
  value !== null && value >= min && value <= max;

/** The bundled effect packages (`effects/<id>/effect.json`), as the catalog loads them. */
type Manifest = { id: string; kind: string; animation?: { slots: string[] } };
const EFFECTS_DIR = path.resolve(import.meta.dirname, "../../../../effects");
const manifests = new Map<string, Manifest>(
  readdirSync(EFFECTS_DIR, { withFileTypes: true })
    .filter((entry) => entry.isDirectory())
    .map((entry) => {
      const manifest = JSON.parse(
        readFileSync(path.join(EFFECTS_DIR, entry.name, "effect.json"), "utf8"),
      ) as Manifest;
      return [manifest.id, manifest];
    }),
);

const styles: { id: string; style: TextStyle }[] = [...TEXT_PRESETS, ...TEXT_TEMPLATES];

describe("bundled text styles and templates (F2.16, F2.19)", () => {
  it("has 15 styles and 13 templates with unique ids", () => {
    expect(TEXT_PRESETS).toHaveLength(15);
    expect(TEXT_TEMPLATES).toHaveLength(13);
    expect(new Set(TEXT_PRESETS.map((p) => p.id)).size).toBe(15);
    expect(new Set(TEXT_TEMPLATES.map((p) => p.id)).size).toBe(13);
  });

  it("gives every style the full TextStyle shape, bundled fonts and values in Rust's ranges", () => {
    const full = shape(DEFAULT_TEXT_STYLE);
    for (const { id, style } of styles) {
      expect(shape(style), id).toEqual(full);
      expect(BUNDLED_FAMILIES, id).toContain(style.font.family);
      expect(inRange(style.size, TEXT_RANGES.size), id).toBe(true);
      expect(inRange(style.letterSpacing, TEXT_RANGES.letterSpacing), id).toBe(true);
      expect(inRange(style.stroke.width, TEXT_RANGES.strokeWidth), id).toBe(true);
      expect(inRange(style.background.padding, TEXT_RANGES.backgroundLength), id).toBe(true);
      expect(inRange(style.background.cornerRadius, TEXT_RANGES.backgroundLength), id).toBe(true);
      expect(inRange(style.glow.radius, TEXT_RANGES.glowRadius), id).toBe(true);
      expect(inRange(style.curve, TEXT_RANGES.curve), id).toBe(true);
      for (const color of [style.fill.color, style.stroke.color, style.background.color, style.glow.color])
        expect(color, id).toMatch(/^#[0-9a-f]{8}$/);
    }
  });

  it("names only installed animation packages, each in a slot it fills, one per slot", () => {
    for (const template of TEXT_TEMPLATES) {
      const slots = template.animations.map((a) => a.slot);
      expect(new Set(slots).size, template.id).toBe(slots.length);
      // A combo covers the whole clip, so it never comes with in or out.
      if (slots.includes("combo")) expect(slots, template.id).toEqual(["combo"]);
      for (const { slot, effect } of template.animations) {
        const manifest = manifests.get(effect);
        expect(manifest, `${template.id}: ${effect}`).toBeDefined();
        expect(manifest?.kind).toBe("animation");
        expect(manifest?.animation?.slots, `${template.id}: ${effect}`).toContain(slot);
      }
    }
  });

  it("has English and Polish names and template texts", () => {
    for (const locale of ["en", "pl"] as const) {
      for (const { id, name } of TEXT_PRESETS) expect(name[locale].trim(), id).not.toBe("");
      for (const { id, name, text } of TEXT_TEMPLATES) {
        expect(name[locale].trim(), id).not.toBe("");
        expect(text[locale].trim(), id).not.toBe("");
      }
    }
    const bigTitle = TEXT_TEMPLATES.find(({ id }) => id === "bigTitle");
    expect(bigTitle?.text.en).toBe("Big title");
    expect(bigTitle?.text.pl).toBe("Wielki tytuł");
  });

  it("keeps positions inside the canvas", () => {
    for (const { position } of TEXT_TEMPLATES) {
      if (position === null) continue;
      expect(Math.abs(position.x ?? 0)).toBeLessThan(0.5);
      expect(Math.abs(position.y ?? 0)).toBeLessThan(0.5);
    }
  });
});
