/**
 * Bundled text styles and templates (F2.16, F2.19; design `text-advanced.md` §6.3). The data, names
 * and default texts live in Rust (`crates/app-core/src/text/library.json`, shared with the MCP
 * tools) and arrive as constants in the bindings; this module only gives them their types. Read a
 * name or text with `localized(text, locale)`.
 */
import {
  type AnimationSlot,
  DEFAULT_TEXT_STYLE as RUST_DEFAULT_TEXT_STYLE,
  TEXT_LIBRARY,
  type TextHighlight,
  type TextStyle,
  type Vec2,
} from "@/bindings";
import type { Locale } from "@/i18n";

/** A text of the bundled data in every UI language. */
export type LocalizedText = Readonly<Record<Locale, string>>;

/** Rust's `TextStyle::default()` (Noto Sans, white, centred, wrapped, no effects, straight). */
export const DEFAULT_TEXT_STYLE: TextStyle = RUST_DEFAULT_TEXT_STYLE;

/** Rust's `TextHighlight::default()`: off, yellow word, pink box. */
export const DEFAULT_HIGHLIGHT: TextHighlight = DEFAULT_TEXT_STYLE.highlight;

export type TextPresetId = (typeof TEXT_LIBRARY.styles)[number]["id"];

export type BundledTextPreset = { id: TextPresetId; name: LocalizedText; style: TextStyle };

/** The Library's *Styles* (F2.16), in display order. */
export const TEXT_PRESETS: readonly BundledTextPreset[] = TEXT_LIBRARY.styles;

export type TextTemplateId = (typeof TEXT_LIBRARY.templates)[number]["id"];

/** One template (F2.19): a style, animation package ids per slot and a position. */
export type BundledTextTemplate = {
  id: TextTemplateId;
  name: LocalizedText;
  /** The default text of the new title. */
  text: LocalizedText;
  style: TextStyle;
  animations: readonly { slot: AnimationSlot; effect: string }[];
  /** Canvas widths / heights from the centre; `null` = centred. */
  position: Vec2 | null;
};

/** The Library's *Templates* (F2.19), in display order. */
export const TEXT_TEMPLATES: readonly BundledTextTemplate[] = TEXT_LIBRARY.templates;
