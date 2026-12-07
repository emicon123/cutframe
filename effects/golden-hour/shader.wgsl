//! Golden hour look (design `effects.md`, task 0540 §A): one per-pixel grade, no neighbourhood taps.
//! The intensity is the instance's `mix`, applied by the generated wrapper. Inputs and the
//! result are premultiplied.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let input = fx_unpremultiply(fx_sample(src, uv));
  var rgb = input.rgb;

  rgb = fx_to_display(fx_to_linear(rgb) * vec3<f32>(1.12, 1.0, 0.82));
  let high = smoothstep(0.45, 1.0, fx_luma(rgb));
  rgb = rgb + vec3<f32>(0.08, 0.03, -0.04) * high;
  rgb = fx_saturation(rgb, 1.1);
  return fx_premultiply(vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), input.a));
}
