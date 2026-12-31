import { describe, expect, it } from "vitest";

import type { EffectInfo_Serialize, EffectInstanceView_Serialize } from "@/bindings";

import {
  addableEffects,
  asPoint,
  catalogOf,
  moveTarget,
  shownParam,
  stackEntries,
  withAxis,
} from "./effectStack";

function info(id: string, kind: EffectInfo_Serialize["kind"], hidden = false): EffectInfo_Serialize {
  return {
    id,
    version: 1,
    kind,
    category: "basic",
    name: { en: id },
    description: null,
    tags: {},
    params: [],
    preview: null,
    defaultDuration: null,
    slots: [],
    looping: false,
    textOnly: false,
    matte: false,
    faces: false,
    hidden,
  };
}

function instance(
  id: string,
  effect: string,
  params: Record<string, unknown> = {},
): EffectInstanceView_Serialize {
  return {
    id,
    effect: { id: effect, version: 1 },
    enabled: true,
    mix: { value: 1 },
    params: Object.fromEntries(Object.entries(params).map(([key, value]) => [key, value])),
    lut: null,
    missing: false,
  } as EffectInstanceView_Serialize;
}

const catalog = catalogOf([
  info("warm-film", "filter"),
  info("adjust", "adjust"),
  info("mask", "effect", true),
  info("shake", "effect"),
  info("vhs", "effect"),
]);

describe("stackEntries", () => {
  it("lists effect packages and uninstalled ones, not looks, masks or keys", () => {
    const clip = {
      effects: [
        instance("f", "warm-film"),
        instance("s", "shake"),
        instance("a", "adjust"),
        instance("m", "mask"),
        instance("v", "vhs"),
        instance("x", "gone"),
      ],
    };
    const entries = stackEntries(clip, catalog);
    expect(entries.map((entry) => [entry.instance.id, entry.index])).toEqual([
      ["s", 1],
      ["v", 4],
      ["x", 5],
    ]);
    expect(entries[2]?.info).toBeNull();
  });

  it("keeps `adjust` out even when the catalog has not loaded", () => {
    expect(stackEntries({ effects: [instance("a", "adjust")] }, catalogOf(null))).toEqual([]);
  });
});

describe("moveTarget", () => {
  const entries = stackEntries(
    { effects: [instance("s", "shake"), instance("f", "warm-film"), instance("v", "vhs")] },
    catalog,
  );

  it("swaps with the neighbouring row, skipping other tabs' instances", () => {
    expect(moveTarget(entries, 1, -1)).toBe(0);
    expect(moveTarget(entries, 0, 1)).toBe(2);
  });

  it("is null at either end", () => {
    expect(moveTarget(entries, 0, -1)).toBeNull();
    expect(moveTarget(entries, 1, 1)).toBeNull();
  });
});

it("offers listed effect packages only", () => {
  expect(addableEffects([...catalog.values()]).map((effect) => effect.id)).toEqual(["shake", "vhs"]);
  expect(addableEffects(null)).toEqual([]);
});

describe("shownParam", () => {
  const param = { id: "amount", default: 0.5 };

  it("shows the static value, else the default", () => {
    expect(shownParam(instance("s", "shake", { amount: { value: 0.2 } }), param, undefined)).toBe(0.2);
    expect(shownParam(instance("s", "shake"), param, undefined)).toBe(0.5);
  });

  it("shows the evaluated value of a keyframed parameter", () => {
    const keyed = instance("s", "shake", {
      amount: { value: 0.2, keyframes: [{ time: 0, value: 0.1, easing: "linear" }] },
    });
    const values = { effect: "s", mix: 1, params: { amount: 0.7 } };
    expect(shownParam(keyed, param, values)).toBe(0.7);
  });
});

it("edits one axis of a point", () => {
  const point = asPoint({ x: 0.2, y: 0.3 }, { x: 0.5, y: 0.5 });
  expect(withAxis(point, "x", 0.9)).toEqual({ x: 0.9, y: 0.3 });
  expect(withAxis(point, "y", 0.1)).toEqual({ x: 0.2, y: 0.1 });
  expect(asPoint("nope", { x: 0.4, y: 0.6 })).toEqual({ x: 0.4, y: 0.6 });
});
