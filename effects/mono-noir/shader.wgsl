//! Noir look (design `effects.md`, task 0540 §A): one per-pixel grade, no neighbourhood taps.
//! The intensity is the instance's `mix`, applied by the generated wrapper. Inputs and the
//! result are premultiplied.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let input = fx_unpremultiply(fx_sample(src, uv));
  var rgb = input.rgb;

  rgb = vec3<f32>(fx_luma(rgb));
  rgb = clamp((rgb - vec3<f32>(0.08)) / 0.84, vec3<f32>(0.0), vec3<f32>(1.0));
  rgb = mix(rgb, rgb * rgb * (vec3<f32>(3.0) - 2.0 * rgb), 0.6);
  return fx_premultiply(vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), input.a));
}
