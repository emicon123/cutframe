//! Soft portrait look (design `effects.md`, task 0540 §A): one per-pixel grade, no neighbourhood taps.
//! The intensity is the instance's `mix`, applied by the generated wrapper. Inputs and the
//! result are premultiplied.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let input = fx_unpremultiply(fx_sample(src, uv));
  var rgb = input.rgb;

  rgb = mix(rgb, vec3<f32>(0.5), 0.12);
  let l = fx_luma(rgb);
  let mid = 1.0 - abs(2.0 * l - 1.0);
  rgb = rgb + vec3<f32>(0.03, 0.01, -0.02) * mid;
  let high = smoothstep(0.7, 1.0, l);
  rgb = rgb - vec3<f32>(0.06 * high);
  rgb = fx_saturation(rgb, 0.95);
  return fx_premultiply(vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), input.a));
}
