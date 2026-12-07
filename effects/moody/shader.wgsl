//! Moody look (design `effects.md`, task 0540 §A): one per-pixel grade, no neighbourhood taps.
//! The intensity is the instance's `mix`, applied by the generated wrapper. Inputs and the
//! result are premultiplied.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let input = fx_unpremultiply(fx_sample(src, uv));
  var rgb = input.rgb;

  rgb = pow(max(rgb, vec3<f32>(1e-6)), vec3<f32>(1.15));
  let green = clamp(rgb.g - max(rgb.r, rgb.b), 0.0, 1.0);
  rgb = mix(rgb, vec3<f32>(fx_luma(rgb)), 0.25 + 0.5 * green);
  let low = 1.0 - smoothstep(0.0, 0.5, fx_luma(rgb));
  rgb = rgb + vec3<f32>(-0.02, 0.0, 0.04) * low;
  return fx_premultiply(vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), input.a));
}
