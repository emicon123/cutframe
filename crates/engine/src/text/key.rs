//! Cache keys of text layers: blake3 over everything that changes the layout or the pixels
//! (design `text.md` §5.3). Floats are hashed by their bits; nothing is allocated.

use app_core::text::{TextAlign, TextCase, TextFill};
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
    }
}

/// The key of `layer` laid out on a `canvas`: content, style, spans and canvas size.
pub fn layer_key(layer: &TextLayer, canvas: (u32, u32)) -> [u8; 32] {
    key(layer, canvas, true)
}

/// The key of `layer`'s layout: [`layer_key`] without the spans, which only paint (a new karaoke
/// word re-rasters but does not lay the text out again).
pub(super) fn layout_key(layer: &TextLayer, canvas: (u32, u32)) -> [u8; 32] {
    key(layer, canvas, false)
}

fn key(layer: &TextLayer, canvas: (u32, u32), spans: bool) -> [u8; 32] {
    let mut key = Key(blake3::Hasher::new());
    key.bytes(layer.content.as_bytes());
    key.style(&layer.style);
    if spans {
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
}
