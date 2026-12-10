//! Vector shapes (design `stickers-shapes.md` §5.4, F2.75): cache keys and the tiny-skia raster
//! of a [`ShapeStyle`].

pub mod raster;

use app_core::{Rgba8, ShapeKind, ShapeStyle};

/// The box of `style` in canvas pixels: width and height are fractions of the canvas width.
pub fn base_size(style: &ShapeStyle, canvas: (u32, u32)) -> (f32, f32) {
    style.pixel_size(canvas.0 as f32)
}

/// The key of `style` drawn on `canvas`: blake3 over everything that changes the raster (like
/// `text::layer_key`; the raster scale is part of the cache key, not of this one).
pub fn layer_key(style: &ShapeStyle, canvas: (u32, u32)) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&[match style.kind {
        ShapeKind::Rectangle => 0,
        ShapeKind::Ellipse => 1,
        ShapeKind::Arrow => 2,
        ShapeKind::Line => 3,
    }]);
    hasher.update(&canvas.0.to_le_bytes());
    hasher.update(&canvas.1.to_le_bytes());
    for value in [
        style.size.x,
        style.size.y,
        style.corner_radius,
        style.stroke.map_or(0.0, |s| s.width),
    ] {
        hasher.update(&value.to_bits().to_le_bytes());
    }
    let transparent = Rgba8 {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };
    let mut color = |c: Rgba8| {
        hasher.update(&[c.r, c.g, c.b, c.a]);
    };
    color(style.fill.unwrap_or(transparent));
    color(style.stroke.map_or(transparent, |s| s.color));
    hasher.update(&[
        u8::from(style.fill.is_some()),
        u8::from(style.stroke.is_some()),
    ]);
    *hasher.finalize().as_bytes()
}
