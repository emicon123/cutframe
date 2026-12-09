/**
 * Pure helpers of the inspector's Transition section (task 0550, design `effects.md` §7): the
 * widget of each parameter from its `ParamInfo`, the value a transition shows for it, and the
 * transition packages grouped like the library. No React and no IPC.
 */
import type { EffectInfo_Serialize, ParamInfo_Serialize, ParamValue } from "@/bindings";
import { categoriesOf } from "@/features/library/effects";

export type ParamWidget = "slider" | "integer" | "toggle" | "choice" | "color";

/**
 * The widget of a parameter: a slider for `float` (the angle hint has no dial yet, so it slides
 * too) and `int`, a check box, a select or a colour field. `point` has no transition widget.
 */
export function paramWidget(param: Pick<ParamInfo_Serialize, "spec">): ParamWidget | null {
  switch (param.spec.type) {
    case "float":
      return "slider";
    case "int":
      return "integer";
    case "bool":
      return "toggle";
    case "choice":
      return "choice";
    case "color":
      return "color";
    default:
      return null;
  }
}

/** The value a transition uses for `param`: its own, else the package default (stored sparse). */
export function paramValue(
  params: Readonly<Partial<Record<string, ParamValue>>>,
  param: Pick<ParamInfo_Serialize, "id" | "default">,
): ParamValue {
  const value = params[param.id];
  return value === undefined ? param.default : value;
}

/** The transition packages by category, in the library's category order. */
export function transitionGroups(
  effects: readonly EffectInfo_Serialize[],
): { category: string; effects: EffectInfo_Serialize[] }[] {
  const transitions = effects.filter((effect) => effect.kind === "transition");
  return categoriesOf(transitions, "transition").map((category) => ({
    category,
    effects: transitions.filter((effect) => effect.category === category),
  }));
}
