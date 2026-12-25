import { describe, expect, it } from "vitest";

import type { EffectInfo_Serialize, EffectInstanceView_Serialize, ParamInfo_Serialize } from "@/bindings";
import { FLICKS_PER_SECOND } from "@/lib/time";

import {
  adjustGroups,
  adjustmentTrackFor,
  canAutoAdjust,
  displayMix,
  displayParam,
  effectKeyframeToggle,
  filterGroups,
  formatScaled,
  hasEffectAnimation,
  kindMap,
  type LookClip,
  lookDrop,
  lookOf,
  lookRefs,
  missingLutsInUse,
  MIX_SCALE,
  parseScaled,
  presetName,
  sharedLut,
  sliderScale,
} from "./looks";

const S = FLICKS_PER_SECOND;
const FRAME = S / 30;

function param(id: string, overrides: Partial<ParamInfo_Serialize> = {}): ParamInfo_Serialize {
  return {
    id,
    name: { en: id },
    spec: { type: "float", min: -1, max: 1, step: null },
    default: 0,
    animatable: true,
    ui: "slider",
    unit: "percent",
    ...overrides,
  };
}

function instance(
  id: string,
  effect: string,
  overrides: Partial<EffectInstanceView_Serialize> = {},
): EffectInstanceView_Serialize {
  return {
    id,
    effect: { id: effect, version: 1 },
    enabled: true,
    mix: { value: 1 },
    params: {},
    lut: null,
    region: null,
    missing: false,
    ...overrides,
  };
}

function lookClip(id: string, effects: EffectInstanceView_Serialize[], start = 0): LookClip {
  return { id, start, duration: 2 * S, effects };
}

const KINDS = kindMap([
  { id: "adjust", kind: "adjust" },
  { id: "warm-film", kind: "filter" },
  { id: "mono-noir", kind: "filter" },
  { id: "gaussian-blur", kind: "effect" },
]);

describe("lookOf", () => {
  it("finds the filter and adjust instances by package kind", () => {
    const clip = lookClip("c", [
      instance("e1", "gaussian-blur"),
      instance("f1", "mono-noir"),
      instance("a1", "adjust"),
    ]);
    expect(lookOf(clip, "filter", KINDS)?.id).toBe("f1");
    expect(lookOf(clip, "adjust", KINDS)?.id).toBe("a1");
    expect(lookRefs([clip, lookClip("d", [])], "filter", KINDS)).toEqual([{ clip: "c", effect: "f1" }]);
  });

  it("still recognises adjust when the catalog is not loaded", () => {
    const clip = lookClip("c", [instance("a1", "adjust")]);
    expect(lookOf(clip, "adjust", kindMap(null))?.id).toBe("a1");
    expect(lookOf(clip, "filter", kindMap(null))).toBeNull();
  });
});

describe("adjustGroups", () => {
  it("groups the adjust parameters as the addendum lists them", () => {
    const ids = [
      "exposure",
      "brightness",
      "contrast",
      "temperature",
      "tint",
      "saturation",
      "highlights",
      "shadows",
      "whites",
      "blacks",
      "vibrance",
      "fade",
      "sharpen",
      "clarity",
      "vignette",
      "grain",
      "lutAmount",
    ];
    // Catalog order differs from the display order on purpose.
    const groups = adjustGroups([...ids].reverse().map((id) => param(id)));
    expect(groups.map((group) => [group.id, group.params.map((p) => p.id)])).toEqual([
      ["light", ["exposure", "brightness", "contrast"]],
      ["colour", ["temperature", "tint", "saturation"]],
      ["tone", ["highlights", "shadows", "whites", "blacks", "vibrance", "fade"]],
      ["detail", ["sharpen", "clarity", "vignette", "grain"]],
      ["lut", ["lutAmount"]],
    ]);
  });

  it("puts unknown float parameters in Other and leaves out non-float ones", () => {
    const groups = adjustGroups([
      param("exposure"),
      param("dehaze"),
      param("mode", { spec: { type: "bool" }, default: false }),
    ]);
    expect(groups.map((group) => [group.id, group.params.map((p) => p.id)])).toEqual([
      ["light", ["exposure"]],
      ["lut", []],
      ["other", ["dehaze"]],
    ]);
  });
});

describe("slider scale", () => {
  it("shows percent parameters x100 in whole steps", () => {
    const scale = sliderScale(param("fade", { spec: { type: "float", min: 0, max: 1, step: null } }));
    expect(scale).toEqual({ min: 0, max: 100, step: 1, factor: 100 });
    expect(formatScaled(0.256, scale)).toBe("26");
    expect(parseScaled("40 %", scale)).toBe(0.4);
    expect(parseScaled("250", scale)).toBe(1);
    expect(parseScaled("abc", scale)).toBeNull();
    expect(parseScaled("12,5", MIX_SCALE)).toBe(0.125);
  });

  it("keeps other units as they are", () => {
    const scale = sliderScale(
      param("radius", { unit: "none", spec: { type: "float", min: 0, max: 4, step: 0.5 } }),
    );
    expect(scale).toEqual({ min: 0, max: 4, step: 0.5, factor: 1 });
    expect(formatScaled(1.256, scale)).toBe("1.26");
  });
});

describe("displayed values", () => {
  const exposure = param("exposure");

  it("uses the stored value, else the default", () => {
    expect(displayParam(null, exposure, undefined)).toBe(0);
    expect(displayParam(instance("a", "adjust"), param("lutAmount", { default: 1 }), undefined)).toBe(1);
    expect(
      displayParam(instance("a", "adjust", { params: { exposure: { value: 0.3 } } }), exposure, undefined),
    ).toBe(0.3);
  });

  it("uses the evaluated value of a keyframed parameter", () => {
    const keyed = instance("a", "adjust", {
      params: {
        exposure: {
          value: 0,
          keyframes: [{ time: 0, value: 0, easing: "linear" }],
        },
      },
      mix: { value: 1, keyframes: [{ time: 0, value: 1, easing: "linear" }] },
    });
    const values = { effect: "a", mix: 0.4, params: { exposure: 0.7 } };
    expect(displayParam(keyed, exposure, values)).toBe(0.7);
    expect(displayMix(keyed, values)).toBe(0.4);
    expect(hasEffectAnimation(lookClip("c", [keyed]))).toBe(true);
    expect(hasEffectAnimation(lookClip("c", [instance("a", "adjust")]))).toBe(false);
  });
});

describe("effectKeyframeToggle", () => {
  const plain = instance("a", "adjust");
  const keyed = instance("b", "adjust", {
    params: {
      contrast: { value: 0, keyframes: [{ time: S, value: 0.5, easing: "linear" }] },
    },
  });
  const of = (clip: LookClip) => lookOf(clip, "adjust", KINDS);

  it("adds an effect keyframe on clips under the playhead", () => {
    const toggle = effectKeyframeToggle([lookClip("c", [plain])], of, "contrast", S / 2, FRAME);
    expect(toggle.state).toBe("static");
    expect(toggle.add).toEqual([{ clip: "c", target: { kind: "effect", effect: "a", param: "contrast" } }]);
  });

  it("removes the keyframe at the playhead", () => {
    const toggle = effectKeyframeToggle([lookClip("c", [keyed])], of, "contrast", S, FRAME);
    expect(toggle.state).toBe("on");
    expect(toggle.remove).toEqual([
      { clip: "c", target: { kind: "effect", effect: "b", param: "contrast" }, time: S },
    ]);
  });

  it("is outside when an animated clip does not contain the playhead", () => {
    const toggle = effectKeyframeToggle([lookClip("c", [keyed])], of, "contrast", 5 * S, FRAME);
    expect(toggle).toMatchObject({ state: "between", outside: true, disabled: true });
  });

  it("skips clips without the instance", () => {
    expect(effectKeyframeToggle([lookClip("c", [])], of, "contrast", 0, FRAME).disabled).toBe(true);
  });
});

describe("LUTs", () => {
  const luts = [
    { id: "l1", name: "Teal", path: "C:\\luts\\teal.cube", missing: true },
    { id: "l2", name: "Warm", path: "C:\\luts\\warm.cube", missing: false },
    { id: "l3", name: "Unused", path: "C:\\luts\\old.cube", missing: true },
  ];

  it("counts only missing LUTs that a clip uses", () => {
    const tracks = [
      { clips: [lookClip("a", [instance("x", "adjust", { lut: "l1" })])] },
      { clips: [lookClip("b", [instance("y", "adjust", { lut: "l2" })]), lookClip("c", [])] },
    ];
    expect(missingLutsInUse({ luts, tracks }).map((lut) => lut.id)).toEqual(["l1"]);
    expect(missingLutsInUse({ luts, tracks: [] })).toEqual([]);
  });

  it("reports the shared LUT of the selection", () => {
    const a = lookClip("a", [instance("x", "adjust", { lut: "l1" })]);
    const b = lookClip("b", [instance("y", "adjust", { lut: "l1" })]);
    const none = lookClip("c", []);
    expect(sharedLut([a, b], KINDS)).toEqual({ value: "l1", mixed: false });
    expect(sharedLut([a, none], KINDS)).toEqual({ value: "l1", mixed: true });
    expect(sharedLut([none], KINDS)).toEqual({ value: null, mixed: false });
  });
});

describe("presets and auto adjust", () => {
  it("accepts trimmed names of 1 to 64 characters", () => {
    expect(presetName("  Vlog look ")).toBe("Vlog look");
    expect(presetName("   ")).toBeNull();
    expect(presetName("x".repeat(65))).toBeNull();
  });

  it("allows auto adjust on media and freeze clips only", () => {
    expect(canAutoAdjust({ source: { kind: "media" }, visual: {} })).toBe(true);
    expect(canAutoAdjust({ source: { kind: "freeze" }, visual: {} })).toBe(true);
    expect(canAutoAdjust({ source: { kind: "media" }, visual: null })).toBe(false);
    expect(canAutoAdjust({ source: { kind: "color" }, visual: {} })).toBe(false);
    expect(canAutoAdjust({ source: { kind: "adjustment" }, visual: null })).toBe(false);
  });
});

describe("library drops and adjustment layers", () => {
  const adjustTrack = {
    id: "adj",
    kind: "adjustment" as const,
    locked: false,
    clips: [{ start: 0, duration: 5 * S }],
  };
  const video = { id: "v", kind: "video" as const, locked: false, clips: [] };

  it("reuses an adjustment track with room, else asks for a new one", () => {
    expect(adjustmentTrackFor([adjustTrack, video], 5 * S)).toBe("adj");
    expect(adjustmentTrackFor([adjustTrack, video], 2 * S)).toBeNull();
    expect(adjustmentTrackFor([{ ...adjustTrack, locked: true }], 6 * S)).toBeNull();
  });

  it("puts a look on a clip that draws or an adjustment clip", () => {
    const drawn = { id: "c", source: { kind: "media" }, visual: {} };
    expect(lookDrop({ kind: "clip", clip: drawn }, [], 0)).toEqual({ kind: "addEffect", clips: ["c"] });
    const layer = { id: "l", source: { kind: "adjustment" }, visual: null };
    expect(lookDrop({ kind: "clip", clip: layer }, [], 0)).toEqual({ kind: "addEffect", clips: ["l"] });
    const song = { id: "s", source: { kind: "media" }, visual: null };
    expect(lookDrop({ kind: "clip", clip: song }, [], 0)).toBeNull();
  });

  it("turns a drop on empty space into an adjustment clip", () => {
    const tracks = [adjustTrack, video];
    expect(lookDrop({ kind: "empty", track: adjustTrack }, tracks, 7 * S)).toEqual({
      kind: "addAdjustmentClip",
      track: "adj",
      start: 7 * S,
    });
    expect(lookDrop({ kind: "empty", track: video }, tracks, 6 * S)).toEqual({
      kind: "addAdjustmentClip",
      track: "adj",
      start: 6 * S,
    });
    expect(lookDrop({ kind: "empty", track: null }, tracks, -S)).toEqual({
      kind: "addAdjustmentClip",
      track: null,
      start: 0,
    });
  });
});

describe("filterGroups", () => {
  const filter = (id: string, category: string) => ({ id, kind: "filter", category }) as EffectInfo_Serialize;

  it("groups filters in the library's category order, unknown ones last", () => {
    const groups = filterGroups(
      [filter("a", "vivid"), filter("b", "natural"), filter("c", "zz-new"), filter("d", "natural")],
      ["natural", "warm", "vivid"],
    );
    expect(groups.map((group) => [group.category, group.effects.map((effect) => effect.id)])).toEqual([
      ["natural", ["b", "d"]],
      ["vivid", ["a"]],
      ["zz-new", ["c"]],
    ]);
  });
});
