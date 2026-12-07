//! Retro 70s look (design `effects.md`, task 0540 §A): one per-pixel grade, no neighbourhood taps.
//! The intensity is the instance's `mix`, applied by the generated wrapper. Inputs and the
//! result are premultiplied.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let input = fx_unpremultiply(fx_sample(src, uv));
  var rgb = input.rgb;

  rgb = mix(rgb, vec3<f32>(0.5), 0.15);
  rgb = rgb * vec3<f32>(1.05, 0.98, 0.78) + vec3<f32>(0.05, 0.04, 0.02);
  rgb = fx_saturation(rgb, 0.8);
  return fx_premultiply(vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), input.a));
}
