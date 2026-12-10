//! Vector shapes (design `stickers-shapes.md` §3.3, F2.75): the style of a rectangle, ellipse,
//! arrow or line clip, its ranges and defaults.
//!
//! Lengths are relative so a shape looks the same on every canvas: `size` and `stroke.width` are
//! fractions of the canvas width (both axes), `corner_radius` is a fraction of the shorter box
//! side. Colours are straight alpha, like every other [`Rgba8`] in the model.

use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

use crate::model::Rgba8;
use crate::props::Vec2;
use crate::time::Time;

/// The outline a shape is drawn with.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum ShapeKind {
    Rectangle,
    Ellipse,
    /// A block arrow pointing right.
    Arrow,
    /// A horizontal round-capped bar.
    Line,
}

impl ShapeKind {
    /// The clip name a new shape gets (data, not UI text).
    pub const fn name(self) -> &'static str {
        match self {
            ShapeKind::Rectangle => "Rectangle",
            ShapeKind::Ellipse => "Ellipse",
            ShapeKind::Arrow => "Arrow",
            ShapeKind::Line => "Line",
        }
    }

    /// Default box size in canvas widths, from the design table.
    pub const fn default_size(self) -> Vec2 {
        match self {
            ShapeKind::Rectangle => Vec2 { x: 0.40, y: 0.25 },
            ShapeKind::Ellipse => Vec2 { x: 0.30, y: 0.30 },
            ShapeKind::Arrow => Vec2 { x: 0.40, y: 0.18 },
            ShapeKind::Line => Vec2 { x: 0.40, y: 0.004 },
        }
    }
}

/// Size in canvas widths (both axes). A shape may bleed past the canvas.
pub const SHAPE_SIZE_RANGE: RangeInclusive<f32> = 0.001..=4.0;
/// [`ShapeStyle::corner_radius`], a fraction of the shorter box side.
pub const SHAPE_RADIUS_RANGE: RangeInclusive<f32> = 0.0..=0.5;
/// [`ShapeStroke::width`], canvas widths.
pub const SHAPE_STROKE_WIDTH_RANGE: RangeInclusive<f32> = 0.0005..=0.25;

/// The field name of a [`ShapeStyle`] out of range, as validated.
pub type ShapeStyleField = &'static str;

/// Default length of a new shape clip (the image length).
pub const DEFAULT_SHAPE_DURATION: Time = Time::from_seconds(5);

/// The outline of a shape.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ShapeStroke {
    pub color: Rgba8,
    /// In canvas widths ([`SHAPE_STROKE_WIDTH_RANGE`]).
    pub width: f32,
}

impl ShapeStroke {
    fn check(&self) -> bool {
        self.width.is_finite() && SHAPE_STROKE_WIDTH_RANGE.contains(&self.width)
    }
}

/// The look of a shape clip. The kind is fixed when the shape is added; every field is
/// finite-checked and inside its range constant.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ShapeStyle {
    pub kind: ShapeKind,
    /// Box width and height as fractions of the canvas width.
    pub size: Vec2,
    /// Rectangles only: fraction of the shorter box side ([`SHAPE_RADIUS_RANGE`]).
    pub corner_radius: f32,
    /// Straight alpha.
    pub fill: Option<Rgba8>,
    pub stroke: Option<ShapeStroke>,
}

impl ShapeStyle {
    /// The default style of a shape of `kind`: white fill, no stroke.
    pub fn new(kind: ShapeKind) -> Self {
        Self {
            kind,
            size: kind.default_size(),
            corner_radius: 0.0,
            fill: Some(Rgba8::rgb(255, 255, 255)),
            stroke: None,
        }
    }

    /// The size in pixels on a canvas `canvas_width` wide (both axes).
    pub fn pixel_size(&self, canvas_width: f32) -> (f32, f32) {
        (self.size.x * canvas_width, self.size.y * canvas_width)
    }

    /// The first field out of range, its range check or the "no paint" rule (`fill`).
    pub fn check(&self) -> Result<(), &'static str> {
        let finite = |v: f32, r: &RangeInclusive<f32>| v.is_finite() && r.contains(&v);
        if !self.size.x.is_finite() || !SHAPE_SIZE_RANGE.contains(&self.size.x) {
            return Err("size.x");
        }
        if !self.size.y.is_finite() || !SHAPE_SIZE_RANGE.contains(&self.size.y) {
            return Err("size.y");
        }
        if !finite(self.corner_radius, &SHAPE_RADIUS_RANGE) {
            return Err("corner_radius");
        }
        if self.fill.is_none() && self.stroke.is_none() {
            return Err("fill");
        }
        if self.stroke.is_some_and(|s| !s.check()) {
            return Err("stroke");
        }
        Ok(())
    }
}

impl Default for ShapeStyle {
    fn default() -> Self {
        Self::new(ShapeKind::Rectangle)
    }
}
