//! Teal & orange look (design `effects.md`, task 0540 §A): one per-pixel grade, no neighbourhood taps.
//! The intensity is the instance's `mix`, applied by the generated wrapper. Inputs and the
//! result are premultiplied.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let input = fx_unpremultiply(fx_sample(src, uv));
  var rgb = input.rgb;

  let l = fx_luma(rgb);
  let low = 1.0 - smoothstep(0.0, 0.55, l);
  let high = smoothstep(0.4, 1.0, l);
  rgb = rgb + vec3<f32>(-0.06, 0.02, 0.06) * low + vec3<f32>(0.07, 0.02, -0.06) * high;
  rgb = mix(rgb, rgb * rgb * (vec3<f32>(3.0) - 2.0 * rgb), 0.2);
  rgb = fx_saturation(rgb, 1.08);
  return fx_premultiply(vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), input.a));
}
