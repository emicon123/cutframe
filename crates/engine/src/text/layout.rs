//! Text layout in canvas pixels (design `text.md` §5.2 steps 1-3): cosmic-text shapes, reorders
//! (bidi), wraps and falls back across fonts; this module places the lines in the text block,
//! bends them around a circle for curved text (`text-advanced.md` §5.2), finds the colour glyphs,
//! the underlines and the layer rectangle. Rich-text spans set the weight, slant, underline and
//! size of their glyphs through cosmic-text's rich text attributes.

use app_core::text::{DEFAULT_FONT_FAMILY, TextAlign};
use cosmic_text::{
    Align, Attrs, Buffer, CacheKeyFlags, Family, FontSystem, Metrics, Shaping, Style,
    UnderlineStyle, Weight, Wrap, fontdb,
};
use swash::scale::{ScaleContext, StrikeWith};
use swash::zeno::{Angle, Transform};

use super::fonts::FontLibrary;
use crate::render::TextLayer;

/// Faces lighter than this get synthetic bold when the style asks for at least this weight.
const BOLD_WEIGHT: u16 = 600;
/// Synthetic bold strength, in em.
const EMBOLDEN_EM: f32 = 0.025;
/// Synthetic italic slant, degrees.
pub(super) const FAKE_ITALIC_DEGREES: f32 = 12.0;
/// The width of an empty title's box, in em.
const EMPTY_WIDTH_EM: f32 = 0.5;
/// Padding of the karaoke box around the spoken word, em (design `captions.md` §5.4).
pub(super) const HIGHLIGHT_BOX_PADDING: f32 = 0.12;
/// Corner radius of the karaoke box, em.
pub(super) const HIGHLIGHT_BOX_RADIUS: f32 = 0.2;

/// How a glyph is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GlyphKind {
    /// A monochrome outline: filled, stroked and tinted by the style.
    Outline,
    /// COLR layers with the font's palette (emoji).
    ColorOutline,
    /// A colour bitmap (CBDT, emoji).
    ColorBitmap,
}

/// One positioned glyph.
#[derive(Debug, Clone, Copy)]
pub(super) struct Glyph {
    pub font: fontdb::ID,
    pub weight: Weight,
    pub id: u16,
    /// Pen position on the baseline, in layer-rectangle pixels.
    pub x: f32,
    pub y: f32,
    /// Font size in canvas pixels.
    pub size: f32,
    pub fake_italic: bool,
    /// Synthetic bold strength in canvas pixels (0: none).
    pub embolden: f32,
    pub kind: GlyphKind,
    /// Byte offset in the layer's `content` of the character the glyph came from.
    pub source: u32,
    /// Advance width in layer-rectangle pixels.
    pub advance: f32,
    /// Index of the visual line in [`Layout::lines`].
    pub line: u32,
    /// Index of the rich-text span in [`TextLayer::rich`] the glyph belongs to.
    pub span: Option<u16>,
    /// Rotation about the pen position, radians clockwise (curved text; 0 when straight).
    pub angle: f32,
    /// The glyph's underline segment, when underlined: the top of the bar relative to `y` and
    /// its thickness, in canvas pixels. Drawn per glyph on curved text and during a reveal.
    pub underline: Option<(f32, f32)>,
}

impl Glyph {
    /// `(dx, dy)` relative to the pen (y down) rotated by the glyph's angle, in layer pixels.
    pub fn place(&self, dx: f32, dy: f32) -> (f32, f32) {
        if self.angle == 0.0 {
            return (self.x + dx, self.y + dy);
        }
        let (sin, cos) = self.angle.sin_cos();
        (self.x + dx * cos - dy * sin, self.y + dx * sin + dy * cos)
    }

    /// The four corners of the glyph's underline segment, if it has one.
    pub fn underline_quad(&self) -> Option<[(f32, f32); 4]> {
        let (dy, h) = self.underline?;
        Some([
            self.place(0.0, dy),
            self.place(self.advance, dy),
            self.place(self.advance, dy + h),
            self.place(0.0, dy + h),
        ])
    }
}

/// An axis-aligned rectangle in layer-rectangle pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// A laid-out title.
#[derive(Debug)]
pub(super) struct Layout {
    /// The layer rectangle in canvas pixels (what `TextMeasure::measure` returns).
    pub size: (f32, f32),
    /// What a gradient fill spans: the text block (lines x line height, widest line), or the
    /// bent ink box of curved text.
    pub paint_box: Rect,
    /// The lines are bent (`TextStyle::curve != 0`): underlines are per glyph and the karaoke
    /// boxes are not drawn.
    pub curved: bool,
    /// The background box (block + padding) and its corner radius, when enabled.
    pub background: Option<(Rect, f32)>,
    /// Font size in canvas pixels.
    pub px: f32,
    pub glyphs: Vec<Glyph>,
    /// Whole underline bars of straight text (empty when curved: see [`Glyph::underline`]).
    pub underlines: Vec<Rect>,
    /// Top and height of each visual line, in layer-rectangle pixels.
    pub lines: Vec<(f32, f32)>,
}

/// Ink extent accumulator.
#[derive(Debug, Clone, Copy)]
struct Extent {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl Extent {
    const EMPTY: Extent = Extent {
        x0: f32::INFINITY,
        y0: f32::INFINITY,
        x1: f32::NEG_INFINITY,
        y1: f32::NEG_INFINITY,
    };

    fn add(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.x0 = self.x0.min(x0);
        self.y0 = self.y0.min(y0);
        self.x1 = self.x1.max(x1);
        self.y1 = self.y1.max(y1);
    }

    fn is_empty(&self) -> bool {
        self.x0 > self.x1
    }
}

/// The swash transform of a glyph's synthetic styles (bold first, then the slant).
pub(super) fn glyph_outline(
    scaler: &mut swash::scale::Scaler<'_>,
    glyph: &Glyph,
) -> Option<swash::scale::outline::Outline> {
    let mut outline = scaler.scale_outline(glyph.id)?;
    if glyph.embolden > 0.0 {
        outline.embolden(glyph.embolden, glyph.embolden);
    }
    if glyph.fake_italic {
        outline.transform(&Transform::skew(
            Angle::from_degrees(FAKE_ITALIC_DEGREES),
            Angle::from_degrees(0.0),
        ));
    }
    Some(outline)
}

impl Layout {
    pub(super) fn new(
        system: &mut FontSystem,
        scaler: &mut ScaleContext,
        library: &FontLibrary,
        layer: &TextLayer,
        canvas: (u32, u32),
    ) -> Self {
        let style = &layer.style;
        let (display, map) = style.case.apply(&layer.content);
        let (cw, ch) = (canvas.0.max(1) as f32, canvas.1.max(1) as f32);
        let px = (style.size * ch).max(1.0);
        let line_height = px * style.line_spacing;
        let family = library
            .family(&style.font.family)
            .or_else(|| library.family(DEFAULT_FONT_FAMILY))
            .unwrap_or(DEFAULT_FONT_FAMILY)
            .to_owned();
        // The weight the family really has (nearest), so the shaper keeps this family; a lighter
        // face than a bold request is emboldened below.
        let weight = library
            .nearest_weight(&family, style.font.italic, style.font.weight)
            .unwrap_or(style.font.weight);
        let mut attrs = Attrs::new()
            .family(Family::Name(&family))
            .weight(Weight(weight))
            .style(if style.font.italic {
                Style::Italic
            } else {
                Style::Normal
            })
            .letter_spacing(style.letter_spacing);
        if style.underline {
            attrs = attrs.underline(UnderlineStyle::Single);
        }
        // Rich-text spans (F2.14): the bytes of `display` whose source char is in the span, and
        // their attributes. The metadata is the span index + 1 (0: no span).
        let span_attrs: Vec<Attrs<'_>> = layer
            .rich
            .iter()
            .enumerate()
            .map(|(index, span)| {
                let o = &span.style;
                let italic = o.italic.unwrap_or(style.font.italic);
                let requested = o.weight.unwrap_or(style.font.weight);
                let weight = library
                    .nearest_weight(&family, italic, requested)
                    .unwrap_or(requested);
                let mut a = attrs
                    .clone()
                    .metadata(index + 1)
                    .weight(Weight(weight))
                    .style(if italic { Style::Italic } else { Style::Normal })
                    .underline(if o.underline.unwrap_or(style.underline) {
                        UnderlineStyle::Single
                    } else {
                        UnderlineStyle::None
                    });
                if let Some(size) = o.size {
                    a = a.metrics(Metrics::new(px * size, px * size * style.line_spacing));
                }
                a
            })
            .collect();
        let span_bytes: Vec<std::ops::Range<usize>> = layer
            .rich
            .iter()
            .map(|span| {
                map.partition_point(|&s| s < span.start)..map.partition_point(|&s| s < span.end)
            })
            .collect();
        let sized = layer.rich.iter().any(|span| span.style.size.is_some());

        let mut buffer = Buffer::new_empty(Metrics::new(px, line_height));
        buffer.set_wrap(if style.wrap {
            Wrap::WordOrGlyph
        } else {
            Wrap::None
        });
        let width = style.wrap.then(|| (style.wrap_width * cw).max(px));
        buffer.set_size(width, None);
        // cosmic-text needs at least one face to shape with: an empty library lays out no
        // lines (the empty-title box).
        if !library.db.is_empty() {
            if layer.rich.is_empty() {
                buffer.set_text(&display, &attrs, Shaping::Advanced, Some(Align::Left));
            } else {
                // Pieces of `display` in order: plain text between the spans, then each span.
                let mut pieces: Vec<(&str, Attrs<'_>)> = Vec::new();
                let mut at = 0;
                for (bytes, span) in span_bytes.iter().zip(&span_attrs) {
                    if bytes.start >= bytes.end {
                        continue;
                    }
                    if at < bytes.start {
                        pieces.push((&display[at..bytes.start], attrs.clone()));
                    }
                    pieces.push((&display[bytes.clone()], span.clone()));
                    at = bytes.end;
                }
                if at < display.len() {
                    pieces.push((&display[at..], attrs.clone()));
                }
                buffer.set_rich_text(pieces, &attrs, Shaping::Advanced, Some(Align::Left));
            }
            buffer.shape_until_scroll(system, false);
        }

        // Byte offset in `display` of each paragraph (buffer line).
        let mut starts = Vec::with_capacity(buffer.lines.len());
        let mut at = 0;
        for line in &buffer.lines {
            starts.push(at);
            at += line.text().len() + line.ending().as_str().len();
        }

        struct Line {
            width: f32,
            top: f32,
            height: f32,
            baseline: f32,
            glyphs: std::ops::Range<usize>,
            underlines: std::ops::Range<usize>,
        }
        let mut lines: Vec<Line> = Vec::new();
        let mut glyphs = Vec::new();
        let mut underlines = Vec::new();
        let mut top = 0.0f32;
        for run in buffer.layout_runs() {
            let first_glyph = glyphs.len();
            let first_underline = underlines.len();
            let base = starts.get(run.line_i).copied().unwrap_or(0);
            let baseline = top + (run.line_y - run.line_top);
            for g in run.glyphs {
                let display_byte = base + g.start;
                let source = map.get(display_byte).copied().unwrap_or(0);
                let face_weight = library.db.face(g.font_id).map_or(400, |f| f.weight.0);
                let span = g.metadata.checked_sub(1).filter(|&i| i < layer.rich.len());
                let requested = span
                    .and_then(|i| layer.rich[i].style.weight)
                    .unwrap_or(style.font.weight);
                let embolden = if requested >= BOLD_WEIGHT && face_weight < BOLD_WEIGHT {
                    EMBOLDEN_EM * g.font_size
                } else {
                    0.0
                };
                glyphs.push(Glyph {
                    font: g.font_id,
                    weight: g.font_weight,
                    id: g.glyph_id,
                    x: g.x + g.font_size * g.x_offset,
                    y: baseline + g.y - g.font_size * g.y_offset,
                    size: g.font_size,
                    fake_italic: g.cache_key_flags.contains(CacheKeyFlags::FAKE_ITALIC),
                    embolden,
                    kind: GlyphKind::Outline,
                    source,
                    advance: g.w,
                    line: lines.len() as u32,
                    span: span.map(|i| i as u16),
                    angle: 0.0,
                    underline: None,
                });
            }
            for decoration in run.decorations {
                if decoration.data.text_decoration.underline == UnderlineStyle::None {
                    continue;
                }
                let range = decoration.glyph_range.clone();
                let Some(span) = run.glyphs.get(range.clone()) else {
                    continue;
                };
                let x0 = span.iter().map(|g| g.x).fold(f32::INFINITY, f32::min);
                let x1 = span
                    .iter()
                    .map(|g| g.x + g.w)
                    .fold(f32::NEG_INFINITY, f32::max);
                if x1 <= x0 {
                    continue;
                }
                let metrics = decoration.data.underline_metrics;
                let size = decoration.font_size;
                let (offset, thickness) = if metrics.thickness > 0.0 {
                    (metrics.offset, metrics.thickness)
                } else {
                    (-0.1, 0.05)
                };
                let thickness = (thickness * size).max(1.0);
                let y = run.line_y - run.line_top + top - offset * size;
                for glyph in &mut glyphs[first_glyph + range.start..first_glyph + range.end] {
                    glyph.underline = Some((y - thickness / 2.0 - glyph.y, thickness));
                }
                underlines.push(Rect {
                    x: x0,
                    y: y - thickness / 2.0,
                    w: x1 - x0,
                    h: thickness,
                });
            }
            lines.push(Line {
                width: run.line_w,
                top,
                height: run.line_height,
                baseline,
                glyphs: first_glyph..glyphs.len(),
                underlines: first_underline..underlines.len(),
            });
            top += run.line_height;
        }
        let line_count = lines.len().max(1);
        let block_w = if glyphs.is_empty() {
            lines
                .iter()
                .map(|l| l.width)
                .fold(EMPTY_WIDTH_EM * px, f32::max)
        } else {
            lines.iter().map(|l| l.width).fold(0.0, f32::max)
        };
        // Size spans make lines taller: the block is then the sum of the line heights (equal to
        // `line_count * line_height` without them, which keeps straight titles bit-identical).
        let block_h = if sized && !lines.is_empty() {
            top
        } else {
            line_count as f32 * line_height
        };

        // Alignment inside the block.
        for line in &lines {
            let dx = match style.align {
                TextAlign::Left => 0.0,
                TextAlign::Center => (block_w - line.width) / 2.0,
                TextAlign::Right => block_w - line.width,
            };
            for glyph in &mut glyphs[line.glyphs.clone()] {
                glyph.x += dx;
            }
            for underline in &mut underlines[line.underlines.clone()] {
                underline.x += dx;
            }
        }

        // Curved text (F2.15, design `text-advanced.md` §5.2): every line bends around one
        // centre after wrapping; the widest line spans `curve × 180°`.
        let curved = style.curve != 0.0 && !glyphs.is_empty();
        if curved {
            bend(
                &mut glyphs,
                &lines.iter().map(|l| l.baseline).collect::<Vec<_>>(),
                block_w,
                style.curve,
                px,
            );
            underlines.clear();
        }

        // Glyph kinds and the ink extent (glyphs can reach outside their line box).
        let mut ink = Extent::EMPTY;
        for glyph in &mut glyphs {
            let Some(font) = system.get_font(glyph.font, glyph.weight) else {
                continue;
            };
            let mut scaler = scaler
                .builder(font.as_swash())
                .size(glyph.size)
                .hint(false)
                .build();
            let bounds = if let Some(outline) = scaler
                .has_color_outlines()
                .then(|| scaler.scale_color_outline(glyph.id))
                .flatten()
            {
                glyph.kind = GlyphKind::ColorOutline;
                let b = outline.bounds();
                Some((b.min.x, b.min.y, b.max.x, b.max.y))
            } else if let Some(image) = scaler
                .has_color_bitmaps()
                .then(|| scaler.scale_color_bitmap(glyph.id, StrikeWith::BestFit))
                .flatten()
            {
                glyph.kind = GlyphKind::ColorBitmap;
                let p = image.placement;
                Some((
                    p.left as f32,
                    p.top as f32 - p.height as f32,
                    (p.left + p.width as i32) as f32,
                    p.top as f32,
                ))
            } else {
                glyph_outline(&mut scaler, glyph).map(|outline| {
                    let b = outline.bounds();
                    (b.min.x, b.min.y, b.max.x, b.max.y)
                })
            };
            if let Some((x0, y0, x1, y1)) = bounds
                && x1 > x0
            {
                if glyph.angle == 0.0 {
                    ink.add(glyph.x + x0, glyph.y - y1, glyph.x + x1, glyph.y - y0);
                } else {
                    for (dx, dy) in [(x0, -y1), (x1, -y1), (x0, -y0), (x1, -y0)] {
                        let (x, y) = glyph.place(dx, dy);
                        ink.add(x, y, x, y);
                    }
                }
            }
            if curved && let Some(quad) = glyph.underline_quad() {
                for (x, y) in quad {
                    ink.add(x, y, x, y);
                }
            }
        }
        for u in &underlines {
            ink.add(u.x, u.y, u.x + u.w, u.y + u.h);
        }

        // The rectangle: content (block or background box, and ink) plus the effect margins,
        // symmetric about the (unbent) block centre so switching an effect on, or bending the
        // lines, never moves the middle of the text.
        let pad = if style.background.enabled {
            style.background.padding * px
        } else {
            0.0
        };
        // The box the background and a gradient cover: the block, or the bent ink of curved
        // text (axis-aligned).
        let paint_box = if curved && !ink.is_empty() {
            Rect {
                x: ink.x0,
                y: ink.y0,
                w: ink.x1 - ink.x0,
                h: ink.y1 - ink.y0,
            }
        } else {
            Rect {
                x: 0.0,
                y: 0.0,
                w: block_w,
                h: block_h,
            }
        };
        let mut content = Extent::EMPTY;
        content.add(
            paint_box.x - pad,
            paint_box.y - pad,
            paint_box.x + paint_box.w + pad,
            paint_box.y + paint_box.h + pad,
        );
        if !ink.is_empty() {
            content.add(ink.x0, ink.y0, ink.x1, ink.y1);
        }
        let em = |v: f32, on: bool| if on { v * px } else { 0.0 };
        let shadow = &style.shadow;
        let margin = em(style.stroke.width, style.stroke.enabled)
            .max(em(shadow.distance + 1.5 * shadow.blur, shadow.enabled))
            .max(em(1.5 * style.glow.radius, style.glow.enabled))
            // The karaoke box, whether a word is spoken or not, so the rectangle never jitters.
            .max(em(
                HIGHLIGHT_BOX_PADDING,
                style.highlight.enabled && style.highlight.box_enabled,
            ))
            // Antialiasing.
            + 1.0;
        let (cx, cy) = (block_w / 2.0, block_h / 2.0);
        let hx = (cx - content.x0).max(content.x1 - cx) + margin;
        let hy = (cy - content.y0).max(content.y1 - cy) + margin;
        let (ox, oy) = (hx - cx, hy - cy);
        for glyph in &mut glyphs {
            glyph.x += ox;
            glyph.y += oy;
        }
        for u in &mut underlines {
            u.x += ox;
            u.y += oy;
        }
        let shift = |r: Rect| Rect {
            x: r.x + ox,
            y: r.y + oy,
            ..r
        };
        let background = style.background.enabled.then(|| {
            let r = Rect {
                x: paint_box.x - pad,
                y: paint_box.y - pad,
                w: paint_box.w + 2.0 * pad,
                h: paint_box.h + 2.0 * pad,
            };
            let radius = (style.background.corner_radius * px)
                .min(r.h / 2.0)
                .min(r.w / 2.0);
            (shift(r), radius)
        });
        Layout {
            size: (2.0 * hx, 2.0 * hy),
            paint_box: shift(paint_box),
            curved,
            background,
            px,
            glyphs,
            underlines,
            lines: lines.iter().map(|l| (l.top + oy, l.height)).collect(),
        }
    }

    /// `(x, baseline)` of every glyph, in layout order.
    pub(super) fn glyph_positions(&self) -> Vec<(f32, f32)> {
        self.glyphs.iter().map(|g| (g.x, g.y)).collect()
    }

    /// `(x, baseline, angle)` of every glyph, in layout order.
    #[cfg(test)]
    pub(super) fn glyph_placements(&self) -> Vec<(f32, f32, f32)> {
        self.glyphs.iter().map(|g| (g.x, g.y, g.angle)).collect()
    }
}

/// Bends the aligned lines of a text block of width `block_w` around one circle (design
/// `text-advanced.md` §5.2): `Θ = curve × π` is the angle the widest line spans, `R = W / |Θ|`
/// the radius at the first line's baseline `b0`, the centre `(W / 2, b0 + s × R)` with
/// `s = sign(curve)` (below the text for an arch). Line `i` with baseline `b_i` uses the
/// concentric radius `R − s × (b_i − b0)`. A glyph whose advance midpoint is `m` from the block
/// centre moves along its circle by the arc length `m`, rotated to the tangent.
fn bend(glyphs: &mut [Glyph], baselines: &[f32], block_w: f32, curve: f32, px: f32) {
    let Some(&b0) = baselines.first() else {
        return;
    };
    let theta = curve * std::f32::consts::PI;
    let s = curve.signum();
    let radius = block_w.max(1.0) / theta.abs();
    let (cx, cy) = (block_w / 2.0, b0 + s * radius);
    for glyph in glyphs {
        let baseline = baselines.get(glyph.line as usize).copied().unwrap_or(b0);
        let r = (radius - s * (baseline - b0)).max(0.5 * px);
        let half = glyph.advance / 2.0;
        let t = (glyph.x + half - cx) / r;
        let angle = s * t;
        let (sin_t, cos_t) = t.sin_cos();
        let (sin_a, cos_a) = angle.sin_cos();
        // The glyph's own offset from the baseline (marks, superscripts), along the normal.
        let d = glyph.y - baseline;
        let mid = (cx + r * sin_t, cy - s * r * cos_t);
        glyph.x = mid.0 - half * cos_a - d * sin_a;
        glyph.y = mid.1 - half * sin_a + d * cos_a;
        glyph.angle = angle;
    }
}
