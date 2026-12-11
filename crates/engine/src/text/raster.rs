//! The text raster (design `text.md` §5.2 step 4): one premultiplied RGBA8 image per layer,
//! drawn bottom to top: background box, shadow, glow, stroke, fill (solid or gradient, with the
//! underline, the karaoke fill spans and the rich-text colours), colour glyphs.
//!
//! Curved text rotates each glyph about its pen; a text reveal (design `text-advanced.md` §5.3)
//! skips hidden glyphs and draws the fading ones with their alpha in every pass. Glyphs are
//! grouped by alpha and by paint, so a plain title draws exactly as before.

use app_core::Rgba8;
use app_core::text::TextFill;
use cosmic_text::FontSystem;
use swash::scale::{ScaleContext, StrikeWith};
use swash::zeno::{Command, PathData};
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, Path, PathBuilder,
    Pixmap, PixmapPaint, Point, SpreadMode, Stroke, Transform,
};

use super::TextImage;
use super::blur::gaussian_blur;
use super::layout::{
    Glyph, GlyphKind, HIGHLIGHT_BOX_PADDING, HIGHLIGHT_BOX_RADIUS, Layout, Rect, glyph_outline,
};
use crate::render::TextLayer;

/// Largest raster side, in pixels (the compositor's scale buckets stay below it).
pub(super) const MAX_SIDE: u32 = 4096;

fn color(c: Rgba8) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, c.a)
}

fn solid(c: Rgba8) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(color(c));
    paint.anti_alias = true;
    paint
}

/// The paint of `fill` over the text `block`: its colour, or the linear gradient from it to
/// `gradient.to` along `gradient.angle` (degrees clockwise, 0 = left to right) across the block.
fn fill_paint(fill: &TextFill, block: Rect) -> Paint<'static> {
    if !fill.gradient.enabled {
        return solid(fill.color);
    }
    let (sin, cos) = fill.gradient.angle.to_radians().sin_cos();
    let half = (block.w * cos.abs() + block.h * sin.abs()) / 2.0;
    let (cx, cy) = (block.x + block.w / 2.0, block.y + block.h / 2.0);
    let shader = LinearGradient::new(
        Point::from_xy(cx - cos * half, cy - sin * half),
        Point::from_xy(cx + cos * half, cy + sin * half),
        vec![
            GradientStop::new(0.0, color(fill.color)),
            GradientStop::new(1.0, color(fill.gradient.to)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    );
    match shader {
        Some(shader) => Paint {
            shader,
            anti_alias: true,
            ..Paint::default()
        },
        None => solid(fill.color),
    }
}

/// Appends a swash path (y up, glyph origin at 0) at the glyph's pen position (y down), rotated
/// by the glyph's angle about the pen.
fn push_glyph_path(builder: &mut PathBuilder, path: impl PathData, glyph: &Glyph) {
    let at = |p: swash::zeno::Vector| glyph.place(p.x, -p.y);
    for command in path.commands() {
        match command {
            Command::MoveTo(p) => {
                let (x, y) = at(p);
                builder.move_to(x, y);
            }
            Command::LineTo(p) => {
                let (x, y) = at(p);
                builder.line_to(x, y);
            }
            Command::QuadTo(c, p) => {
                let ((cx, cy), (x, y)) = (at(c), at(p));
                builder.quad_to(cx, cy, x, y);
            }
            Command::CurveTo(c1, c2, p) => {
                let ((x1, y1), (x2, y2), (x, y)) = (at(c1), at(c2), at(p));
                builder.cubic_to(x1, y1, x2, y2, x, y);
            }
            Command::Close => builder.close(),
        }
    }
}

/// A closed quadrilateral (a rotated underline segment).
fn push_quad(builder: &mut PathBuilder, quad: [(f32, f32); 4]) {
    builder.move_to(quad[0].0, quad[0].1);
    for (x, y) in &quad[1..] {
        builder.line_to(*x, *y);
    }
    builder.close();
}

fn push_rect(builder: &mut PathBuilder, r: Rect) {
    if let Some(rect) = tiny_skia::Rect::from_xywh(r.x, r.y, r.w, r.h) {
        builder.push_rect(rect);
    }
}

/// A rounded rectangle (circular corners of `radius`).
fn rounded_rect(r: Rect, radius: f32) -> Option<Path> {
    if radius <= 0.0 {
        return tiny_skia::Rect::from_xywh(r.x, r.y, r.w, r.h).map(PathBuilder::from_rect);
    }
    // Cubic approximation of a quarter circle.
    const KAPPA: f32 = 0.552_284_8;
    let k = radius * KAPPA;
    let (x0, y0, x1, y1) = (r.x, r.y, r.x + r.w, r.y + r.h);
    let mut b = PathBuilder::new();
    b.move_to(x0 + radius, y0);
    b.line_to(x1 - radius, y0);
    b.cubic_to(x1 - radius + k, y0, x1, y0 + radius - k, x1, y0 + radius);
    b.line_to(x1, y1 - radius);
    b.cubic_to(x1, y1 - radius + k, x1 - radius + k, y1, x1 - radius, y1);
    b.line_to(x0 + radius, y1);
    b.cubic_to(x0 + radius - k, y1, x0, y1 - radius + k, x0, y1 - radius);
    b.line_to(x0, y0 + radius);
    b.cubic_to(x0, y0 + radius - k, x0 + radius - k, y0, x0 + radius, y0);
    b.close();
    b.finish()
}

/// A colour glyph ready to draw.
enum ColorGlyph {
    /// COLR layers: path and premultiplied-ready colour each.
    Layers(Vec<(Path, Rgba8)>),
    /// Premultiplied RGBA bitmap at raster resolution, its top-left pixel and the rotation
    /// (radians clockwise) about the pen in raster pixels.
    Bitmap(Pixmap, (i32, i32), f32, (f32, f32)),
}

/// The paint of a group of glyphs.
#[derive(Debug, Clone, Copy, PartialEq)]
enum PaintKey {
    /// The style's fill (solid or gradient).
    Style,
    /// The karaoke fill span with this index.
    Karaoke(usize),
    /// A rich-text span's solid colour.
    Color(Rgba8),
}

/// Paths drawn with one alpha (1 without a reveal; a soft reveal makes a few levels).
struct AlphaGroup {
    alpha: f32,
    /// Glyphs and underlines by paint, in first-use order.
    fills: Vec<(PaintKey, PathBuilder)>,
    /// Every monochrome glyph and underline of this alpha (what the stroke outlines).
    all: PathBuilder,
    colors: Vec<ColorGlyph>,
}

/// Everything the passes draw, built once.
struct Shapes {
    groups: Vec<Group>,
}

/// An [`AlphaGroup`] with its paths finished.
struct Group {
    alpha: f32,
    fills: Vec<(PaintKey, Path)>,
    all: Option<Path>,
    colors: Vec<ColorGlyph>,
}

impl AlphaGroup {
    fn new(alpha: f32) -> Self {
        Self {
            alpha,
            // The style's fill first, as the only fill path of a plain title.
            fills: vec![(PaintKey::Style, PathBuilder::new())],
            all: PathBuilder::new(),
            colors: Vec::new(),
        }
    }

    fn fill(&mut self, key: PaintKey) -> &mut PathBuilder {
        let index = match self.fills.iter().position(|(k, _)| *k == key) {
            Some(index) => index,
            None => {
                self.fills.push((key, PathBuilder::new()));
                self.fills.len() - 1
            }
        };
        &mut self.fills[index].1
    }
}

/// The paint of `glyph`: a karaoke span, else its rich-text colour, else the style's fill.
fn paint_of(layer: &TextLayer, glyph: &Glyph) -> PaintKey {
    if let Some(index) = layer
        .spans
        .iter()
        .position(|s| s.range.contains(&glyph.source))
    {
        return PaintKey::Karaoke(index);
    }
    match glyph
        .span
        .and_then(|i| layer.rich.get(usize::from(i)))
        .and_then(|span| span.style.color)
    {
        Some(color) => PaintKey::Color(color),
        None => PaintKey::Style,
    }
}

/// The alpha of each glyph under the layer's reveal (all 1 without one).
fn reveal_alphas(layout: &Layout, layer: &TextLayer) -> Vec<f32> {
    let Some(reveal) = layer.reveal else {
        return vec![1.0; layout.glyphs.len()];
    };
    let units = app_core::text::reveal_units(&layer.content, reveal.unit);
    layout
        .glyphs
        .iter()
        .map(|glyph| {
            let index = units
                .partition_point(|&start| start <= glyph.source)
                .saturating_sub(1);
            reveal.alpha(index)
        })
        .collect()
}

/// The paths of `layout` in layer-rectangle pixels; colour bitmaps at `scale`.
fn shapes(
    system: &mut FontSystem,
    scaler: &mut ScaleContext,
    layout: &Layout,
    layer: &TextLayer,
    (sx, sy): (f32, f32),
) -> Shapes {
    let alphas = reveal_alphas(layout, layer);
    // Underlines are drawn per glyph when glyphs rotate or hide; otherwise as whole bars.
    let per_glyph_underlines = layout.curved || layer.reveal.is_some();
    let mut groups: Vec<AlphaGroup> = vec![AlphaGroup::new(1.0)];
    for (glyph, &alpha) in layout.glyphs.iter().zip(&alphas) {
        if alpha <= 0.0 {
            continue;
        }
        let Some(font) = system.get_font(glyph.font, glyph.weight) else {
            continue;
        };
        let group = match groups.iter().position(|g| g.alpha == alpha) {
            Some(index) => &mut groups[index],
            None => {
                groups.push(AlphaGroup::new(alpha));
                groups.last_mut().expect("just pushed")
            }
        };
        let swash_font = font.as_swash();
        match glyph.kind {
            GlyphKind::Outline => {
                let mut scaler = scaler
                    .builder(swash_font)
                    .size(glyph.size)
                    .hint(false)
                    .build();
                let Some(outline) = glyph_outline(&mut scaler, glyph) else {
                    continue;
                };
                let paint = paint_of(layer, glyph);
                push_glyph_path(group.fill(paint), outline.path(), glyph);
                push_glyph_path(&mut group.all, outline.path(), glyph);
                if per_glyph_underlines && let Some(quad) = glyph.underline_quad() {
                    push_quad(group.fill(paint), quad);
                    push_quad(&mut group.all, quad);
                }
            }
            GlyphKind::ColorOutline => {
                let mut scaler = scaler
                    .builder(swash_font)
                    .size(glyph.size)
                    .hint(false)
                    .build();
                let Some(outline) = scaler.scale_color_outline(glyph.id) else {
                    continue;
                };
                let palette = swash_font.color_palettes().next();
                let mut layers = Vec::with_capacity(outline.len());
                for i in 0..outline.len() {
                    let Some(layer_outline) = outline.get(i) else {
                        continue;
                    };
                    let rgba = layer_outline
                        .color_index()
                        .filter(|&i| i != 0xffff)
                        .and_then(|i| palette.map(|p| p.get(i)))
                        .map_or(layer.style.fill.color, |[r, g, b, a]| Rgba8 { r, g, b, a });
                    let mut builder = PathBuilder::new();
                    push_glyph_path(&mut builder, layer_outline.path(), glyph);
                    if let Some(path) = builder.finish() {
                        layers.push((path, rgba));
                    }
                }
                group.colors.push(ColorGlyph::Layers(layers));
            }
            GlyphKind::ColorBitmap => {
                let mut scaler = scaler
                    .builder(swash_font)
                    .size(glyph.size * sy)
                    .hint(false)
                    .build();
                let Some(image) = scaler.scale_color_bitmap(glyph.id, StrikeWith::BestFit) else {
                    continue;
                };
                let p = image.placement;
                let mut data = image.data;
                for px in data.as_chunks_mut::<4>().0 {
                    let a = u16::from(px[3]);
                    for c in &mut px[..3] {
                        *c = ((u16::from(*c) * a + 127) / 255) as u8;
                    }
                }
                let Some(size) = tiny_skia::IntSize::from_wh(p.width, p.height) else {
                    continue;
                };
                let Some(pixmap) = Pixmap::from_vec(data, size) else {
                    continue;
                };
                let pen = (glyph.x * sx, glyph.y * sy);
                let at = (pen.0.round() as i32 + p.left, pen.1.round() as i32 - p.top);
                group
                    .colors
                    .push(ColorGlyph::Bitmap(pixmap, at, glyph.angle, pen));
            }
        }
    }
    if !per_glyph_underlines {
        let group = &mut groups[0];
        for u in &layout.underlines {
            push_rect(group.fill(PaintKey::Style), *u);
            push_rect(&mut group.all, *u);
        }
    }
    Shapes {
        groups: groups
            .into_iter()
            .map(|g| Group {
                alpha: g.alpha,
                fills: g
                    .fills
                    .into_iter()
                    .filter_map(|(key, b)| b.finish().map(|p| (key, p)))
                    .collect(),
                all: g.all.finish(),
                colors: g.colors,
            })
            .collect(),
    }
}

/// `c` with its alpha multiplied by `alpha`.
fn faded(c: Rgba8, alpha: f32) -> Rgba8 {
    if alpha >= 1.0 {
        return c;
    }
    Rgba8 {
        a: (f32::from(c.a) * alpha).round() as u8,
        ..c
    }
}

/// The paint of `key` at `alpha`.
fn group_paint(key: PaintKey, layer: &TextLayer, box_: Rect, alpha: f32) -> Paint<'static> {
    let mut paint = match key {
        PaintKey::Style => fill_paint(&layer.style.fill, box_),
        PaintKey::Karaoke(index) => fill_paint(&layer.spans[index].fill, box_),
        PaintKey::Color(color) => solid(color),
    };
    if alpha < 1.0 {
        paint.shader.apply_opacity(alpha);
    }
    paint
}

/// Draws the colour glyphs at `alpha`.
fn draw_colors(pixmap: &mut Pixmap, colors: &[ColorGlyph], to_px: Transform, alpha: f32) {
    for glyph in colors {
        match glyph {
            ColorGlyph::Layers(layers) => {
                for (path, rgba) in layers {
                    pixmap.fill_path(
                        path,
                        &solid(faded(*rgba, alpha)),
                        FillRule::Winding,
                        to_px,
                        None,
                    );
                }
            }
            ColorGlyph::Bitmap(bitmap, (x, y), angle, (px, py)) => {
                let transform = if *angle == 0.0 {
                    Transform::identity()
                } else {
                    Transform::from_rotate_at(angle.to_degrees(), *px, *py)
                };
                pixmap.draw_pixmap(
                    *x,
                    *y,
                    bitmap.as_ref(),
                    &PixmapPaint {
                        opacity: alpha,
                        ..PixmapPaint::default()
                    },
                    transform,
                    None,
                );
            }
        }
    }
}

/// `alpha` (0..=1 per pixel) tinted with the premultiplied `tint`, as a pixmap.
fn tinted(alpha: &[f32], (w, h): (u32, u32), tint: Rgba8) -> Option<Pixmap> {
    let mut pixmap = Pixmap::new(w, h)?;
    let a = f32::from(tint.a) / 255.0;
    let rgb = [tint.r, tint.g, tint.b].map(|c| f32::from(c) / 255.0 * a);
    for (px, &m) in pixmap
        .data_mut()
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(alpha)
    {
        let m = m.clamp(0.0, 1.0);
        px[0] = (rgb[0] * m * 255.0).round() as u8;
        px[1] = (rgb[1] * m * 255.0).round() as u8;
        px[2] = (rgb[2] * m * 255.0).round() as u8;
        px[3] = (a * m * 255.0).round() as u8;
    }
    Some(pixmap)
}

/// The karaoke boxes of the glyphs from `range`: one rounded rectangle per visual line, padded by
/// [`HIGHLIGHT_BOX_PADDING`] em.
pub(super) fn span_boxes(layout: &Layout, range: &std::ops::Range<u32>) -> Vec<(Rect, f32)> {
    let mut extents: Vec<(u32, f32, f32)> = Vec::new();
    for glyph in layout.glyphs.iter().filter(|g| range.contains(&g.source)) {
        let (x0, x1) = (glyph.x, glyph.x + glyph.advance);
        match extents.iter_mut().find(|(line, _, _)| *line == glyph.line) {
            Some((_, a, b)) => {
                *a = a.min(x0);
                *b = b.max(x1);
            }
            None => extents.push((glyph.line, x0, x1)),
        }
    }
    let pad = HIGHLIGHT_BOX_PADDING * layout.px;
    extents
        .into_iter()
        .filter_map(|(line, x0, x1)| {
            let &(top, height) = layout.lines.get(line as usize)?;
            let rect = Rect {
                x: x0 - pad,
                y: top - pad,
                w: x1 - x0 + 2.0 * pad,
                h: height + 2.0 * pad,
            };
            let radius = (HIGHLIGHT_BOX_RADIUS * layout.px).min(rect.h / 2.0);
            Some((rect, radius))
        })
        .collect()
}

pub(super) fn raster(
    system: &mut FontSystem,
    scaler: &mut ScaleContext,
    layout: &Layout,
    layer: &TextLayer,
    scale: f32,
) -> TextImage {
    let side = |v: f32| ((v * scale).ceil().max(1.0) as u32).min(MAX_SIDE);
    let (w, h) = (side(layout.size.0), side(layout.size.1));
    let empty = || TextImage {
        width: w,
        height: h,
        pixels: vec![0; w as usize * h as usize * 4],
    };
    let Some(mut pixmap) = Pixmap::new(w, h) else {
        return empty();
    };
    let (sx, sy) = (w as f32 / layout.size.0, h as f32 / layout.size.1);
    let to_px = Transform::from_scale(sx, sy);
    let style = &layer.style;
    let px = layout.px;
    let shapes = shapes(system, scaler, layout, layer, (sx, sy));
    let stroke = (style.stroke.enabled && style.stroke.width > 0.0).then(|| Stroke {
        width: 2.0 * style.stroke.width * px,
        line_join: LineJoin::Round,
        line_cap: LineCap::Round,
        ..Stroke::default()
    });

    // 1. Background box.
    if let Some((rect, radius)) = layout.background
        && let Some(path) = rounded_rect(rect, radius)
    {
        pixmap.fill_path(
            &path,
            &solid(style.background.color),
            FillRule::Winding,
            to_px,
            None,
        );
    }

    // 1b. Karaoke boxes: per visual line, from the span's first glyph to its last, the line's
    // height, padded (design `captions.md` §5.4).
    // Not on curved text: a rotated box per glyph is not worth it for captions.
    for span in layer.spans.iter().filter(|_| !layout.curved) {
        let Some(box_color) = span.background else {
            continue;
        };
        for (rect, radius) in span_boxes(layout, &span.range) {
            if let Some(path) = rounded_rect(rect, radius) {
                pixmap.fill_path(&path, &solid(box_color), FillRule::Winding, to_px, None);
            }
        }
    }

    // 2-3. Shadow and glow: the blurred silhouette of what 4-6 draw.
    let shadow = &style.shadow;
    let glow = &style.glow;
    if shadow.enabled || glow.enabled {
        let mut silhouette = Pixmap::new(w, h).expect("same size as the raster");
        for group in &shapes.groups {
            let white = solid(faded(Rgba8::rgb(255, 255, 255), group.alpha));
            for (_, path) in &group.fills {
                silhouette.fill_path(path, &white, FillRule::Winding, to_px, None);
            }
            if let (Some(stroke), Some(all)) = (&stroke, &group.all) {
                silhouette.stroke_path(all, &white, stroke, to_px, None);
            }
            draw_colors(&mut silhouette, &group.colors, to_px, group.alpha);
        }
        let alpha: Vec<f32> = silhouette
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| f32::from(p[3]) / 255.0)
            .collect();
        let size = (w as usize, h as usize);
        let raster_px = px * (sx + sy) / 2.0;
        if shadow.enabled {
            let mut blurred = alpha.clone();
            gaussian_blur(&mut blurred, size, shadow.blur / 2.0 * raster_px);
            if let Some(tint) = tinted(&blurred, (w, h), shadow.color) {
                let (sin, cos) = shadow.angle.to_radians().sin_cos();
                let d = shadow.distance * px;
                pixmap.draw_pixmap(
                    0,
                    0,
                    tint.as_ref(),
                    &PixmapPaint {
                        quality: tiny_skia::FilterQuality::Bilinear,
                        ..PixmapPaint::default()
                    },
                    Transform::from_translate(cos * d * sx, sin * d * sy),
                    None,
                );
            }
        }
        if glow.enabled {
            let mut blurred = alpha;
            gaussian_blur(&mut blurred, size, glow.radius / 2.0 * raster_px);
            if let Some(tint) = tinted(&blurred, (w, h), glow.color) {
                pixmap.draw_pixmap(
                    0,
                    0,
                    tint.as_ref(),
                    &PixmapPaint::default(),
                    Transform::identity(),
                    None,
                );
            }
        }
    }

    // 4. Stroke: twice the width, centred on the outline; the fill covers the inner half.
    if let Some(stroke) = &stroke {
        for group in &shapes.groups {
            if let Some(all) = &group.all {
                let paint = solid(faded(style.stroke.color, group.alpha));
                pixmap.stroke_path(all, &paint, stroke, to_px, None);
            }
        }
    }

    // 5. Fill: the style's fill, then the karaoke spans and the rich-text colours.
    for group in &shapes.groups {
        for (key, path) in &group.fills {
            let paint = group_paint(*key, layer, layout.paint_box, group.alpha);
            pixmap.fill_path(path, &paint, FillRule::Winding, to_px, None);
        }
    }

    // 6. Colour glyphs keep their own colours.
    for group in &shapes.groups {
        draw_colors(&mut pixmap, &group.colors, to_px, group.alpha);
    }

    TextImage {
        width: w,
        height: h,
        pixels: pixmap.take(),
    }
}
