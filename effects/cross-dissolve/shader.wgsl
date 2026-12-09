//! Cross dissolve (design `effects.md` §5.3): side A (`src`) blends into side B (`src_b`) as
//! `fx.progress` runs from 0 to 1. Both inputs and the result are premultiplied, so a plain mix
//! also blends transparent edges correctly.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let p = clamp(fx.progress, 0.0, 1.0);
  return mix(fx_sample(src, uv), fx_sample(src_b, uv), p);
}
