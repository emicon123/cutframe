//! Warm film look (design `effects.md` §5.3). Inputs and the result are premultiplied.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let input = fx_unpremultiply(fx_sample(src, uv));
  let strength = clamp(params.strength, 0.0, 1.0);
  let luma = fx_luma(input.rgb);
  // Softer colour: pull part of the way to grey.
  var rgb = mix(vec3<f32>(luma), input.rgb, 1.0 - 0.12 * strength);
  // Warm or cool tint around the luma axis, so white stays roughly white.
  let shift = params.temperature * 0.08 * strength;
  rgb = rgb + vec3<f32>(shift, 0.0, -shift);
  // Fade: lift the blacks and pull the highlights down a little.
  let faded = rgb * (1.0 - 0.10 * params.fade * strength) + vec3<f32>(0.06 * params.fade * strength);
  return fx_premultiply(vec4<f32>(clamp(faded, vec3<f32>(0.0), vec3<f32>(1.0)), input.a));
}
