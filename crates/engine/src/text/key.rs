//! Cache keys of text layers: blake3 over everything that changes the layout or the pixels
//! (design `text.md` §5.3). Floats are hashed by their bits; nothing is allocated.

use app_core::effects::RevealUnit;
use app_core::text::{TextAlign, TextCase, TextFill, TextSpan};
use app_core::{Rgba8, TextStyle};

use crate::render::TextLayer;

struct Key(blake3::Hasher);

impl Key {
    fn bytes(&mut self, bytes: &[u8]) {
        self.u64(bytes.len() as u64);
        self.0.update(bytes);
    }
    fn u64(&mut self, v: u64) {
        self.0.update(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.update(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.u32(v.to_bits());
    }
    fn bool(&mut self, v: bool) {
        self.0.update(&[u8::from(v)]);
    }
    fn color(&mut self, c: Rgba8) {
        self.0.update(&[c.r, c.g, c.b, c.a]);
    }
    fn fill(&mut self, fill: &TextFill) {
        self.color(fill.color);
        self.bool(fill.gradient.enabled);
        self.color(fill.gradient.to);
        self.f32(fill.gradient.angle);
    }
    fn style(&mut self, s: &TextStyle) {
        self.bytes(s.font.family.as_bytes());
        self.u32(u32::from(s.font.weight));
        self.bool(s.font.italic);
        self.f32(s.size);
        self.fill(&s.fill);
        self.bool(s.underline);
        self.u32(match s.case {
            TextCase::AsTyped => 0,
            TextCase::Upper => 1,
            TextCase::Lower => 2,
            TextCase::Title => 3,
        });
        self.u32(match s.align {
            TextAlign::Left => 0,
            TextAlign::Center => 1,
            TextAlign::Right => 2,
        });
        self.f32(s.letter_spacing);
        self.f32(s.line_spacing);
        self.bool(s.wrap);
        self.f32(s.wrap_width);
        let st = &s.stroke;
        self.bool(st.enabled);
        self.color(st.color);
        self.f32(st.width);
        let sh = &s.shadow;
        self.bool(sh.enabled);
        self.color(sh.color);
        self.f32(sh.blur);
        self.f32(sh.distance);
        self.f32(sh.angle);
        let bg = &s.background;
        self.bool(bg.enabled);
        self.color(bg.color);
        self.f32(bg.padding);
        self.f32(bg.corner_radius);
        let g = &s.glow;
        self.bool(g.enabled);
        self.color(g.color);
        self.f32(g.radius);
        let h = &s.highlight;
        self.bool(h.enabled);
        self.color(h.color);
        self.bool(h.box_enabled);
        self.color(h.box_color);
        self.f32(s.curve);
    }
    /// An optional value: a presence byte, then the value (or nothing).
    fn opt<T>(&mut self, value: Option<T>, write: impl FnOnce(&mut Self, T)) {
        self.bool(value.is_some());
        if let Some(value) = value {
            write(self, value);
        }
    }
    fn rich(&mut self, spans: &[TextSpan]) {
        self.u64(spans.len() as u64);
        for span in spans {
            self.u32(span.start);
            self.u32(span.end);
            let o = &span.style;
            self.opt(o.color, Self::color);
            self.opt(o.weight, |k, w| k.u32(u32::from(w)));
            self.opt(o.italic, Self::bool);
            self.opt(o.underline, Self::bool);
            self.opt(o.size, Self::f32);
        }
    }
}

/// The key of `layer` laid out on a `canvas`: content, style, rich-text spans, fill spans, the
/// reveal and canvas size. A cut reveal keys whole units and a soft one 1/8 units (the plan
/// quantises the position), so a typewriter re-rasters once per char, not per frame.
pub fn layer_key(layer: &TextLayer, canvas: (u32, u32)) -> [u8; 32] {
    key(layer, canvas, true)
}

/// The key of `layer`'s layout: [`layer_key`] without the fill spans and the reveal, which only
/// paint (a new karaoke word or a typed char re-rasters but does not lay the text out again).
pub(super) fn layout_key(layer: &TextLayer, canvas: (u32, u32)) -> [u8; 32] {
    key(layer, canvas, false)
}

fn key(layer: &TextLayer, canvas: (u32, u32), spans: bool) -> [u8; 32] {
    let mut key = Key(blake3::Hasher::new());
    key.bytes(layer.content.as_bytes());
    key.style(&layer.style);
    key.rich(&layer.rich);
    if spans {
        key.opt(layer.reveal, |k, r| {
            k.u32(match r.unit {
                RevealUnit::Char => 0,
                RevealUnit::Word => 1,
            });
            k.f32(r.position);
            k.f32(r.soft);
        });
        key.u64(layer.spans.len() as u64);
        for span in &layer.spans {
            key.u32(span.range.start);
            key.u32(span.range.end);
            key.fill(&span.fill);
            key.bool(span.background.is_some());
            key.color(span.background.unwrap_or(Rgba8::BLACK));
        }
    }
    key.u32(canvas.0);
    key.u32(canvas.1);
    *key.0.finalize().as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::FillSpan;

    fn layer() -> TextLayer {
        TextLayer {
            content: "Hello".into(),
            style: TextStyle::default(),
            spans: Vec::new(),
            rich: Vec::new(),
            reveal: None,
        }
    }

    #[test]
    fn every_input_changes_the_key() {
        let base = layer_key(&layer(), (1920, 1080));
        assert_eq!(base, layer_key(&layer(), (1920, 1080)));
        assert_ne!(base, layer_key(&layer(), (1080, 1920)));
        let mut other = layer();
        other.content.push('!');
        assert_ne!(base, layer_key(&other, (1920, 1080)));
        let mut other = layer();
        other.style.glow.radius = 0.31;
        assert_ne!(base, layer_key(&other, (1920, 1080)));
        let mut other = layer();
        other.style.shadow.enabled = true;
        assert_ne!(base, layer_key(&other, (1920, 1080)));
        let mut other = layer();
        other.spans.push(FillSpan {
            range: 0..1,
            fill: TextFill::default(),
            background: None,
        });
        let span = layer_key(&other, (1920, 1080));
        assert_ne!(base, span);
        assert_eq!(
            layout_key(&layer(), (1920, 1080)),
            layout_key(&other, (1920, 1080))
        );
        other.spans[0].background = Some(Rgba8::BLACK);
        assert_ne!(span, layer_key(&other, (1920, 1080)));
        let mut other = layer();
        other.style.highlight.box_enabled = true;
        assert_ne!(base, layer_key(&other, (1920, 1080)));
    }

    /// Curve and rich spans change the layout; a reveal changes only the raster (design
    /// `text-advanced.md` §5.4).
    #[test]
    fn curve_and_spans_change_the_layout_a_reveal_only_the_raster() {
        use app_core::effects::RevealValue;
        use app_core::text::SpanStyle;

        let canvas = (1920, 1080);
        let base = layout_key(&layer(), canvas);
        let mut curved = layer();
        curved.style.curve = 0.5;
        assert_ne!(base, layout_key(&curved, canvas));
        let bold = |weight| TextSpan {
            start: 0,
            end: 2,
            style: SpanStyle {
                weight,
                ..SpanStyle::default()
            },
        };
        let mut rich = layer();
        rich.rich.push(bold(Some(700)));
        let with_span = layout_key(&rich, canvas);
        assert_ne!(base, with_span);
        rich.rich[0] = bold(Some(800));
        assert_ne!(with_span, layout_key(&rich, canvas));
        rich.rich[0].style.weight = None;
        rich.rich[0].style.italic = Some(false);
        assert_ne!(with_span, layout_key(&rich, canvas), "presence is keyed");

        let mut revealed = layer();
        let reveal = RevealValue {
            unit: RevealUnit::Char,
            position: 2.0,
            soft: 0.0,
        };
        revealed.reveal = Some(reveal);
        assert_eq!(base, layout_key(&revealed, canvas));
        let raster = layer_key(&revealed, canvas);
        assert_ne!(layer_key(&layer(), canvas), raster);
        revealed.reveal = Some(RevealValue {
            position: 3.0,
            ..reveal
        });
        assert_ne!(raster, layer_key(&revealed, canvas));
        revealed.reveal = Some(RevealValue {
            unit: RevealUnit::Word,
            ..reveal
        });
        assert_ne!(raster, layer_key(&revealed, canvas));
    }
}
