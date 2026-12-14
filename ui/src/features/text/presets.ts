/**
 * Bundled text styles and templates (F2.16, F2.19; design `text-advanced.md` §6.3, decisions 5
 * and 9): whole `TextStyle` values and template compositions as data, typed against the
 * bindings. Rust validates every value on apply. Bundled fonts only (`text.md` §12), so a style
 * looks the same on every computer. Names and template texts live in i18n (`t.text.presets`,
 * `t.text.templates`).
 */
import type { AnimationSlot, TextHighlight, TextStyle, Vec2 } from "@/bindings";

/** Rust's `TextHighlight::default()`: off, yellow word, pink box. */
export const DEFAULT_HIGHLIGHT: TextHighlight = {
  enabled: false,
  color: "#ffd400ff",
  boxEnabled: false,
  boxColor: "#e0245eff",
};

/** Rust's `TextStyle::default()` (Noto Sans, white, centred, wrapped, no effects, straight). */
export const DEFAULT_TEXT_STYLE: TextStyle = {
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
  highlight: DEFAULT_HIGHLIGHT,
};

/** The font families shipped with the app (`fonts/`). */
export const BUNDLED_FAMILIES = ["Noto Sans", "Montserrat", "Anton", "Lobster", "Bebas Neue"] as const;

type Family = (typeof BUNDLED_FAMILIES)[number];

const font = (family: Family, weight = 400, italic = false): TextStyle["font"] => ({
  family,
  weight,
  italic,
});
const solid = (color: string): TextStyle["fill"] => ({ ...DEFAULT_TEXT_STYLE.fill, color });
const stroke = (width: number, color = "#000000ff"): TextStyle["stroke"] => ({ enabled: true, color, width });
const SOFT_SHADOW: TextStyle["shadow"] = {
  enabled: true,
  color: "#000000b3",
  blur: 0.12,
  distance: 0.04,
  angle: 90,
};
/** A hard drop shadow with no blur, like a comic or a retro print. */
const hardShadow = (color: string, distance = 0.08): TextStyle["shadow"] => ({
  enabled: true,
  color,
  blur: 0,
  distance,
  angle: 45,
});
const box = (color: string, padding = 0.3, cornerRadius = 0.2): TextStyle["background"] => ({
  enabled: true,
  color,
  padding,
  cornerRadius,
});

export type TextPresetId =
  | "classic"
  | "boldOutline"
  | "boxed"
  | "yellowPop"
  | "neon"
  | "sunset"
  | "bebasBanner"
  | "minimal"
  | "comic"
  | "softGlow"
  | "ocean"
  | "fire"
  | "elegant"
  | "sticker"
  | "retro";

export type BundledTextPreset = { id: TextPresetId; style: TextStyle };

/** The Library's *Styles* (F2.16), in display order. */
export const TEXT_PRESETS: readonly BundledTextPreset[] = [
  {
    id: "classic",
    style: { ...DEFAULT_TEXT_STYLE, font: font("Noto Sans", 600), shadow: SOFT_SHADOW },
  },
  {
    id: "boldOutline",
    style: { ...DEFAULT_TEXT_STYLE, font: font("Montserrat", 800), stroke: stroke(0.12) },
  },
  {
    id: "boxed",
    style: { ...DEFAULT_TEXT_STYLE, font: font("Noto Sans", 500), background: box("#000000b3") },
  },
  {
    id: "yellowPop",
    style: {
      ...DEFAULT_TEXT_STYLE,
      font: font("Anton"),
      case: "upper",
      fill: solid("#ffd400ff"),
      stroke: stroke(0.12),
      shadow: { ...SOFT_SHADOW, color: "#00000099", blur: 0.08, distance: 0.06 },
    },
  },
  {
    id: "neon",
    style: {
      ...DEFAULT_TEXT_STYLE,
      font: font("Lobster"),
      fill: solid("#ff4fd8ff"),
      glow: { enabled: true, color: "#ff4fd8cc", radius: 0.4 },
    },
  },
  {
    id: "sunset",
    style: {
      ...DEFAULT_TEXT_STYLE,
      font: font("Montserrat", 900),
      fill: { color: "#ff8a00ff", gradient: { enabled: true, to: "#ff2d95ff", angle: 90 } },
    },
  },
  {
    id: "bebasBanner",
    style: {
      ...DEFAULT_TEXT_STYLE,
      font: font("Bebas Neue"),
      letterSpacing: 0.05,
      background: box("#d81e2cff", 0.3, 0.1),
    },
  },
  {
    id: "minimal",
    style: {
      ...DEFAULT_TEXT_STYLE,
      font: font("Noto Sans", 300),
      fill: solid("#111111ff"),
      background: box("#ffffffe6", 0.35, 0.15),
    },
  },
  {
    id: "comic",
    style: {
      ...DEFAULT_TEXT_STYLE,
      font: font("Anton"),
      case: "upper",
      stroke: stroke(0.16),
      shadow: hardShadow("#000000ff"),
    },
  },
  {
    id: "softGlow",
    style: {
      ...DEFAULT_TEXT_STYLE,
      font: font("Montserrat", 700),
      glow: { enabled: true, color: "#ffffffb3", radius: 0.35 },
    },
  },
  {
    id: "ocean",
    style: {
      ...DEFAULT_TEXT_STYLE,
      font: font("Montserrat", 900),
      fill: { color: "#00c6ffff", gradient: { enabled: true, to: "#0052d4ff", angle: 90 } },
      shadow: SOFT_SHADOW,
    },
  },
  {
    id: "fire",
    style: {
      ...DEFAULT_TEXT_STYLE,
      font: font("Anton"),
      case: "upper",
      fill: { color: "#ffd400ff", gradient: { enabled: true, to: "#ff3b00ff", angle: 90 } },
      stroke: stroke(0.08),
    },
  },
  {
    id: "elegant",
    style: {
      ...DEFAULT_TEXT_STYLE,
      font: font("Noto Sans", 300, true),
      case: "upper",
      letterSpacing: 0.15,
      shadow: SOFT_SHADOW,
    },
  },
  {
    id: "sticker",
    style: {
      ...DEFAULT_TEXT_STYLE,
      font: font("Bebas Neue"),
      fill: solid("#111111ff"),
      background: box("#ffd400ff", 0.3, 0.5),
    },
  },
  {
    id: "retro",
    style: {
      ...DEFAULT_TEXT_STYLE,
      font: font("Bebas Neue"),
      letterSpacing: 0.04,
      fill: solid("#ffe14dff"),
      stroke: stroke(0.1, "#ff2e88ff"),
      shadow: hardShadow("#00e5ffff", 0.1),
    },
  },
];

export type TextTemplateId =
  | "bigTitle"
  | "lowerThird"
  | "subscribe"
  | "typewriter"
  | "neonSign"
  | "arcBadge"
  | "chapter"
  | "shortsHook"
  | "quote"
  | "endCard"
  | "locationTag"
  | "reaction"
  | "breakingNews";

/** One template (F2.19): a style, animation package ids per slot and a position. */
export type BundledTextTemplate = {
  id: TextTemplateId;
  style: TextStyle;
  animations: readonly { slot: AnimationSlot; effect: string }[];
  /** Canvas widths / heights from the centre; `null` = centred. */
  position: Vec2 | null;
};

const presetStyle = (id: TextPresetId): TextStyle =>
  TEXT_PRESETS.find((preset) => preset.id === id)?.style ?? DEFAULT_TEXT_STYLE;

/** The Library's *Templates* (F2.19), in display order. Texts are `t.text.templates[id].text`. */
export const TEXT_TEMPLATES: readonly BundledTextTemplate[] = [
  {
    id: "bigTitle",
    style: {
      ...DEFAULT_TEXT_STYLE,
      font: font("Anton"),
      size: 0.14,
      case: "upper",
      stroke: stroke(0.1),
      shadow: SOFT_SHADOW,
    },
    animations: [
      { slot: "in", effect: "zoom-in" },
      { slot: "out", effect: "fade-out" },
    ],
    position: null,
  },
  {
    id: "lowerThird",
    style: {
      ...DEFAULT_TEXT_STYLE,
      font: font("Montserrat", 700),
      size: 0.05,
      align: "left",
      background: box("#000000cc", 0.4, 0.15),
    },
    animations: [
      { slot: "in", effect: "slide-in-left" },
      { slot: "out", effect: "slide-out-left" },
    ],
    position: { x: -0.25, y: 0.32 },
  },
  {
    id: "subscribe",
    style: {
      ...DEFAULT_TEXT_STYLE,
      font: font("Montserrat", 900),
      size: 0.07,
      background: box("#e62117ff", 0.35, 0.5),
    },
    animations: [{ slot: "combo", effect: "pulse" }],
    position: { x: 0, y: 0.3 },
  },
  {
    id: "typewriter",
    style: { ...DEFAULT_TEXT_STYLE, size: 0.06, shadow: SOFT_SHADOW },
    animations: [
      { slot: "in", effect: "typewriter" },
      { slot: "out", effect: "fade-out" },
    ],
    position: null,
  },
  {
    id: "neonSign",
    style: { ...presetStyle("neon"), size: 0.1 },
    animations: [
      { slot: "in", effect: "letters-fade-in" },
      { slot: "out", effect: "fade-out" },
    ],
    position: null,
  },
  {
    id: "arcBadge",
    style: {
      ...DEFAULT_TEXT_STYLE,
      font: font("Bebas Neue"),
      size: 0.09,
      fill: solid("#ffd400ff"),
      stroke: stroke(0.1),
      curve: 0.45,
    },
    animations: [
      { slot: "in", effect: "bounce-in" },
      { slot: "out", effect: "zoom-out" },
    ],
    position: null,
  },
  {
    id: "chapter",
    style: { ...presetStyle("elegant"), font: font("Bebas Neue"), size: 0.12, letterSpacing: 0.1 },
    animations: [
      { slot: "in", effect: "letters-fade-in" },
      { slot: "out", effect: "fade-out" },
    ],
    position: null,
  },
  {
    id: "shortsHook",
    style: { ...presetStyle("yellowPop"), size: 0.09 },
    animations: [
      { slot: "in", effect: "bounce-in" },
      { slot: "out", effect: "fade-out" },
    ],
    position: { x: 0, y: -0.3 },
  },
  {
    id: "quote",
    style: { ...DEFAULT_TEXT_STYLE, font: font("Lobster"), size: 0.07, shadow: SOFT_SHADOW, wrapWidth: 0.7 },
    animations: [
      { slot: "in", effect: "word-by-word" },
      { slot: "out", effect: "fade-out" },
    ],
    position: null,
  },
  {
    id: "endCard",
    style: { ...presetStyle("sunset"), size: 0.1, shadow: SOFT_SHADOW },
    animations: [
      { slot: "in", effect: "zoom-in" },
      { slot: "out", effect: "zoom-out" },
    ],
    position: null,
  },
  {
    id: "locationTag",
    style: {
      ...DEFAULT_TEXT_STYLE,
      font: font("Montserrat", 600),
      size: 0.04,
      align: "left",
      fill: solid("#111111ff"),
      background: box("#ffffffe6", 0.35, 0.3),
    },
    animations: [
      { slot: "in", effect: "slide-in-right" },
      { slot: "out", effect: "slide-out-right" },
    ],
    position: { x: 0.3, y: -0.38 },
  },
  {
    id: "reaction",
    style: { ...presetStyle("comic"), size: 0.16, fill: solid("#ffd400ff") },
    animations: [
      { slot: "in", effect: "spin-in" },
      { slot: "out", effect: "spin-out" },
    ],
    position: null,
  },
  {
    id: "breakingNews",
    style: {
      ...DEFAULT_TEXT_STYLE,
      font: font("Bebas Neue"),
      size: 0.06,
      align: "left",
      letterSpacing: 0.03,
      background: box("#d81e2cff", 0.3, 0.05),
    },
    animations: [
      { slot: "in", effect: "slide-in-left" },
      { slot: "out", effect: "slide-out-left" },
    ],
    position: { x: -0.25, y: 0.34 },
  },
];
