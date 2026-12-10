//! Film grain (design `effects.md` §5.3): per-frame noise in cells of `size`/1080 of the input
//! height, so grain looks the same at every resolution; strongest in the mid-tones.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let aspect = fx.size.x / fx.size.y;
  let cell = floor(vec2<f32>(uv.x * aspect, uv.y) * 1080.0 / params.size);
  let base = fx_unpremultiply(fx_sample(src, uv));
  let s = fx.seed + fx.frame * 7919u;
  let mono = fx_hash(cell, s) - 0.5;
  let noise = select(
    vec3<f32>(mono),
    vec3<f32>(mono, fx_hash(cell + vec2<f32>(0.0, 4096.0), s) - 0.5, fx_hash(cell + vec2<f32>(4096.0, 0.0), s) - 0.5),
    params.colour != 0u,
  );
  let luma = fx_luma(base.rgb);
  let weight = 1.0 - 0.6 * abs(2.0 * luma - 1.0);
  let rgb = base.rgb + noise * 0.3 * params.amount * weight;
  return fx_premultiply(vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), base.a));
}
