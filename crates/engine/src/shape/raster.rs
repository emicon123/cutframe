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
    // The outline lies inside the box, so the box edges never cut it (at most, it fills the box).
    let stroke_width = style.stroke.map_or(0.0, |stroke| {
        (stroke.width * canvas.0 as f32 * scale).clamp(0.01, (w.min(h) * 0.99).max(0.01))
    });
    let Some(path) = path(style, (w, h), stroke_width / 2.0) else {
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
        let paint = Paint {
            shader: tiny_skia::Shader::SolidColor(color(stroke.color)),
            anti_alias: true,
            ..Paint::default()
        };
        let stroke = Stroke {
            width: stroke_width,
            // A round join would round the corners of a rectangle without a radius.
            line_join: if style.kind == ShapeKind::Rectangle {
                LineJoin::Miter
            } else {
                LineJoin::Round
            },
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

/// The outline `inset` pixels inside a `w` x `h` box at the raster's pixel size.
fn path(style: &ShapeStyle, (w, h): (f32, f32), inset: f32) -> Option<Path> {
    let rect = Rect::from_ltrb(inset, inset, w - inset, h - inset)?;
    match style.kind {
        ShapeKind::Rectangle => {
            let radius = (style.corner_radius * w.min(h)).clamp(0.0, w.min(h) / 2.0);
            rounded_rect(rect, (radius - inset).max(0.0))
        }
        // The line's paint is its fill (design §3.3): a bar with round caps.
        ShapeKind::Line => rounded_rect(rect, rect.width().min(rect.height()) / 2.0),
        ShapeKind::Ellipse => {
            let mut builder = PathBuilder::new();
            builder.push_oval(rect);
            builder.finish()
        }
        ShapeKind::Arrow => arrow(rect),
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
fn arrow(rect: Rect) -> Option<Path> {
    let (x0, y0, x1, y1) = (rect.left(), rect.top(), rect.right(), rect.bottom());
    let cy = (y0 + y1) / 2.0;
    let shaft = rect.height() * 0.225;
    let neck = x0 + rect.width() * 0.6;
    let mut b = PathBuilder::new();
    b.move_to(x0, cy - shaft);
    b.line_to(neck, cy - shaft);
    b.line_to(neck, y0);
    b.line_to(x1, cy);
    b.line_to(neck, y1);
    b.line_to(neck, cy + shaft);
    b.line_to(x0, cy + shaft);
    b.close();
    b.finish()
}

#[cfg(test)]
mod tests {
    use app_core::{ShapeStroke, Vec2};

    use super::*;

    const CANVAS: (u32, u32) = (1000, 1000);

    /// A 400 x 200 shape with a 20 px outline and no fill.
    fn outlined(kind: ShapeKind) -> TextImage {
        let style = ShapeStyle {
            size: Vec2 { x: 0.4, y: 0.2 },
            fill: None,
            stroke: Some(ShapeStroke {
                color: Rgba8::rgb(255, 255, 255),
                width: 0.02,
            }),
            ..ShapeStyle::new(kind)
        };
        raster(&style, CANVAS, 1.0)
    }

    fn alpha(image: &TextImage, x: u32, y: u32) -> u8 {
        image.pixels[((y * image.width + x) * 4 + 3) as usize]
    }

    /// Opaque pixels from the left edge inwards along row `y`.
    fn left_edge(image: &TextImage, y: u32) -> usize {
        (0..image.width)
            .take_while(|x| alpha(image, *x, y) > 127)
            .count()
    }

    #[test]
    fn the_box_does_not_cut_the_outline() {
        for kind in [ShapeKind::Rectangle, ShapeKind::Ellipse, ShapeKind::Line] {
            let image = outlined(kind);
            let middle = left_edge(&image, 100);
            assert!((19..=21).contains(&middle), "{kind:?}: {middle} px");
        }
        // The outline of an ellipse only touches the edges: it is not flattened against them.
        let ellipse = outlined(ShapeKind::Ellipse);
        let touching = (0..200).filter(|y| alpha(&ellipse, 0, *y) > 127).count();
        assert!(touching < 30, "{touching} px of the left edge are covered");
        // The tip of an arrow is round and whole.
        let arrow = outlined(ShapeKind::Arrow);
        let tip = (0..200).filter(|y| alpha(&arrow, 398, *y) > 127).count();
        assert!((1..20).contains(&tip), "{tip} px at the tip");
    }

    #[test]
    fn a_rectangle_keeps_sharp_corners() {
        let image = outlined(ShapeKind::Rectangle);
        assert_eq!(alpha(&image, 0, 0), 255);
        assert_eq!(alpha(&image, 399, 199), 255);
        assert_eq!(alpha(&image, 200, 100), 0, "no fill");
    }

    #[test]
    fn an_outline_wider_than_the_shape_fills_the_box() {
        let style = ShapeStyle {
            size: Vec2 { x: 0.1, y: 0.02 },
            stroke: Some(ShapeStroke {
                color: Rgba8::rgb(255, 0, 0),
                width: 0.25,
            }),
            ..ShapeStyle::new(ShapeKind::Rectangle)
        };
        let image = raster(&style, CANVAS, 1.0);
        assert_eq!(&image.pixels[..4], &[255, 0, 0, 255]);
        assert_eq!(alpha(&image, 50, 10), 255);
    }
}
