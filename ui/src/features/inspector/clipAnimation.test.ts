import { describe, expect, it } from "vitest";

import type { ClipAnimations_Serialize, EffectInfo_Serialize } from "@/bindings";

import {
  animationDuration,
  animationDurationEditable,
  animationEffectId,
  animationOptions,
  animationWindowsScaled,
} from "./clipAnimation";

function effect(
  id: string,
  kind: EffectInfo_Serialize["kind"],
  slots: EffectInfo_Serialize["slots"],
  name: Record<string, string>,
  looping = false,
): EffectInfo_Serialize {
  return {
    id,
    version: 1,
    kind,
    category: "other",
    name,
    description: null,
    tags: {},
    params: [],
    preview: null,
    defaultDuration: null,
    looping,
    textOnly: false,
    matte: false,
    faces: false,
    slots,
    hidden: false,
  };
}

const FADE = effect("fade-in", "animation", ["in"], { en: "Fade in", pl: "Pojawienie się" });
const ZOOM = effect("zoom-in", "animation", ["in"], { en: "Zoom in", pl: "Przybliżenie" });
const SLIDE = effect("slide-out-left", "animation", ["out"], { en: "Slide out", pl: "Wyjazd" });
const KEN = effect("ken-burns", "animation", ["combo"], { en: "Ken Burns", pl: "Ken Burns" });
const PULSE = effect("pulse", "animation", ["combo"], { en: "Pulse", pl: "Pulsowanie" }, true);
const FILTER = effect("warm-film", "filter", [], { en: "Warm film", pl: "Ciepły film" });
const ALL = [ZOOM, FADE, SLIDE, KEN, PULSE, FILTER];

const animation = (id: string, duration = 500) => ({ effect: { id, version: 1 }, duration });

describe("animationOptions", () => {
  it("lists only the animation packages that fill the slot, sorted by localized name", () => {
    expect(animationOptions(ALL, "in", "en").map((option) => option.id)).toEqual(["fade-in", "zoom-in"]);
    expect(animationOptions(ALL, "in", "pl").map((option) => option.id)).toEqual(["fade-in", "zoom-in"]);
    expect(animationOptions(ALL, "out", "en").map((option) => option.id)).toEqual(["slide-out-left"]);
    expect(animationOptions(ALL, "combo", "en").map((option) => option.id)).toEqual(["ken-burns", "pulse"]);
  });

  it("ignores packages of other kinds", () => {
    expect(animationOptions([FILTER], "in", "en")).toEqual([]);
  });
});

describe("animationEffectId / animationDuration", () => {
  it("reads the slot, and falls back to empty", () => {
    const animations: ClipAnimations_Serialize = { in: animation("fade-in", 750) };
    expect(animationEffectId(animations, "in")).toBe("fade-in");
    expect(animationDuration(animations, "in")).toBe(750);
    expect(animationEffectId(animations, "out")).toBeNull();
    expect(animationDuration(animations, "out")).toBe(0);
    expect(animationEffectId(undefined, "in")).toBeNull();
  });
});

describe("animationDurationEditable", () => {
  it("edits in and out, and a combo only when it loops", () => {
    expect(animationDurationEditable(FADE, "in")).toBe(true);
    expect(animationDurationEditable(SLIDE, "out")).toBe(true);
    expect(animationDurationEditable(KEN, "combo")).toBe(false);
    expect(animationDurationEditable(PULSE, "combo")).toBe(true);
    expect(animationDurationEditable(null, "in")).toBe(true);
    expect(animationDurationEditable(null, "combo")).toBe(false);
  });
});

describe("animationWindowsScaled", () => {
  it("is true when in + out is longer than the clip", () => {
    const animations: ClipAnimations_Serialize = {
      in: animation("fade-in", 600),
      out: animation("slide-out-left", 600),
    };
    expect(animationWindowsScaled(animations, 1000)).toBe(true);
    expect(animationWindowsScaled(animations, 1200)).toBe(false);
  });

  it("is true for a lone window longer than the clip", () => {
    expect(animationWindowsScaled({ in: animation("fade-in", 1500) }, 1000)).toBe(true);
    expect(animationWindowsScaled(undefined, 1000)).toBe(false);
  });
});
