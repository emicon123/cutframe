//! The shape raster (design `stickers-shapes.md` §5.4): one premultiplied RGBA8 image per shape,
//! filled then stroked with tiny-skia.

use app_core::{Rgba8, ShapeKind, ShapeStyle};
use tiny_skia::{
    Color, FillRule, LineJoin, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, Transform,
};

use super::base_size;
use crate::text::TextImage;

/// Rasters `style` for `canvas` at `scale` render pixels per canvas pixel. The result is
/// premultiplied sRGB RGBA8, the same image type as a text raster.
pub fn raster(style: &ShapeStyle, canvas: (u32, u32), scale: f32) -> TextImage {
    let (w, h) = base_size(style, canvas);
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let width = ((w * scale).round() as u32).clamp(1, 4096);
    let height = ((h * scale).round() as u32).clamp(1, 4096);
    let Some(mut pixmap) = Pixmap::new(width, height) else {
        return empty();
    };
    let (w, h) = (w * scale, h * scale);
    let Some(path) = path(style, w, h) else {
        return empty();
    };
    let transform = Transform::identity();
    if let Some(fill) = style.fill {
        let paint = Paint {
            shader: tiny_skia::Shader::SolidColor(color(fill)),
            anti_alias: true,
            ..Paint::default()
        };
        pixmap.fill_path(&path, &paint, FillRule::Winding, transform, None);
    }
    if let Some(stroke) = style.stroke {
        let width = (stroke.width * canvas.0 as f32 * scale).max(0.01);
        let paint = Paint {
            shader: tiny_skia::Shader::SolidColor(color(stroke.color)),
            anti_alias: true,
            ..Paint::default()
        };
        let stroke = Stroke {
            width,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, transform, None);
    }
    TextImage {
        width,
        height,
        pixels: pixmap.take(),
    }
}

fn empty() -> TextImage {
    TextImage {
        width: 1,
        height: 1,
        pixels: vec![0; 4],
    }
}

fn color(c: Rgba8) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, c.a)
}

/// The outline inside a `w` x `h` box at the raster's pixel size.
fn path(style: &ShapeStyle, w: f32, h: f32) -> Option<Path> {
    let rect = Rect::from_xywh(0.0, 0.0, w, h)?;
    match style.kind {
        ShapeKind::Rectangle => {
            let radius = (style.corner_radius * w.min(h)).clamp(0.0, w.min(h) / 2.0);
            rounded_rect(rect, radius)
        }
        // The line's paint is its fill (design §3.3): a bar with round caps.
        ShapeKind::Line => rounded_rect(rect, w.min(h) / 2.0),
        ShapeKind::Ellipse => {
            let mut builder = PathBuilder::new();
            builder.push_oval(rect);
            builder.finish()
        }
        ShapeKind::Arrow => arrow(w, h),
    }
}

/// A rectangle with corners rounded by `radius` (cubic approximation of a quarter circle).
fn rounded_rect(rect: Rect, radius: f32) -> Option<Path> {
    let (x0, y0) = (rect.left(), rect.top());
    let (x1, y1) = (rect.right(), rect.bottom());
    if radius <= 0.0 {
        let mut builder = PathBuilder::new();
        builder.push_rect(rect);
        return builder.finish();
    }
    const KAPPA: f32 = 0.552_284_8;
    let k = radius * KAPPA;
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

/// A block arrow pointing right: shaft 45% of the height, head 40% of the width.
fn arrow(w: f32, h: f32) -> Option<Path> {
    let cy = h / 2.0;
    let shaft = h * 0.225;
    let neck = w * 0.6;
    let mut b = PathBuilder::new();
    b.move_to(0.0, cy - shaft);
    b.line_to(neck, cy - shaft);
    b.line_to(neck, 0.0);
    b.line_to(w, cy);
    b.line_to(neck, h);
    b.line_to(neck, cy + shaft);
    b.line_to(0.0, cy + shaft);
    b.close();
    b.finish()
}
