//! Pixelate (design `effects.md` §5.3): square cells `size` input heights wide; each cell shows
//! the average of four samples around its centre.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let aspect = fx.size.x / fx.size.y;
  let scale = vec2<f32>(aspect, 1.0);
  let centre = (floor(uv * scale / params.size) + vec2<f32>(0.5)) * params.size / scale;
  let d = vec2<f32>(params.size * 0.25) / scale;
  return (fx_sample(src, centre + vec2<f32>(-d.x, -d.y)) + fx_sample(src, centre + vec2<f32>(d.x, -d.y))
    + fx_sample(src, centre + vec2<f32>(-d.x, d.y)) + fx_sample(src, centre + vec2<f32>(d.x, d.y))) * 0.25;
}
