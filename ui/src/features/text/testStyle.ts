/** Test fixtures: a `TextStyle` like Rust's `TextStyle::default()` and text clip sources. */
import type { ClipSource_Serialize, TextStyle } from "@/bindings";

export const TEXT_STYLE: TextStyle = {
  font: { family: "Noto Sans", weight: 400, italic: false },
  size: 0.08,
  fill: { color: "#ffffffff", gradient: { enabled: false, to: "#ffd400ff", angle: 90 } },
  underline: false,
  case: "asTyped",
  align: "center",
  letterSpacing: 0,
  lineSpacing: 1.2,
  wrap: true,
  wrapWidth: 0.9,
  stroke: { enabled: false, color: "#000000ff", width: 0.08 },
  shadow: { enabled: false, color: "#00000099", blur: 0.06, distance: 0.06, angle: 45 },
  background: { enabled: false, color: "#000000b3", padding: 0.25, cornerRadius: 0.2 },
  glow: { enabled: false, color: "#ffffffcc", radius: 0.3 },
  curve: 0,
  highlight: { enabled: false, color: "#ffd400ff", boxEnabled: false, boxColor: "#e0245eff" },
};

type TextSource = Extract<ClipSource_Serialize, { kind: "text" }>;

/** A text clip source with `content` and the default style, changed by `style`. */
export function textSource(content: string, style: Partial<TextStyle> = {}): TextSource {
  return { kind: "text", content, style: { ...TEXT_STYLE, ...style }, words: [] };
}
