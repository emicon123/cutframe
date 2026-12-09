import { describe, expect, it } from "vitest";

import type { EffectInfo_Serialize, ParamInfo_Serialize } from "@/bindings";

import { paramValue, paramWidget, transitionGroups } from "./params";

const param = (spec: ParamInfo_Serialize["spec"], id = "p"): ParamInfo_Serialize => ({
  id,
  name: { en: id },
  spec,
  default: 0.5,
  animatable: false,
  ui: null,
  unit: null,
});

const pkg = (id: string, kind: EffectInfo_Serialize["kind"], category: string) =>
  ({ id, kind, category }) as EffectInfo_Serialize;

describe("paramWidget", () => {
  it("picks the widget from the parameter type", () => {
    expect(paramWidget(param({ type: "float", min: 0, max: 1, step: null }))).toBe("slider");
    expect(paramWidget(param({ type: "int", min: 1, max: 8 }))).toBe("integer");
    expect(paramWidget(param({ type: "bool" }))).toBe("toggle");
    expect(paramWidget(param({ type: "choice", options: [] }))).toBe("choice");
    expect(paramWidget(param({ type: "color" }))).toBe("color");
    expect(paramWidget(param({ type: "point" }))).toBeNull();
  });
});

describe("paramValue", () => {
  it("shows the stored value, else the package default", () => {
    const softness = param({ type: "float", min: 0, max: 1, step: null }, "softness");
    expect(paramValue({}, softness)).toBe(0.5);
    expect(paramValue({ softness: 0.2 }, softness)).toBe(0.2);
    expect(paramValue({ other: "x" }, softness)).toBe(0.5);
  });
});

describe("transitionGroups", () => {
  it("groups transition packages in the library's category order", () => {
    const groups = transitionGroups([
      pkg("zoom-in", "transition", "zoom"),
      pkg("mono", "filter", "blackWhite"),
      pkg("cross-dissolve", "transition", "basic"),
      pkg("push", "transition", "slide"),
      pkg("dip", "transition", "basic"),
    ]);
    expect(groups.map((group) => [group.category, group.effects.map((effect) => effect.id)])).toEqual([
      ["basic", ["cross-dissolve", "dip"]],
      ["slide", ["push"]],
      ["zoom", ["zoom-in"]],
    ]);
  });
});
