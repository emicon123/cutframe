//! Flash (design `effects.md` §5.3): the picture flashes to `params.color` at the middle of the
//! window, where side A (`src`) cuts to side B (`src_b`) under the flash. Inputs and the result
//! are premultiplied; the colour parameter is straight alpha.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let p = clamp(fx.progress, 0.0, 1.0);
  let base = mix(fx_sample(src, uv), fx_sample(src_b, uv), smoothstep(0.45, 0.55, p));
  let peak = 1.0 - abs(p * 2.0 - 1.0);
  return mix(base, fx_premultiply(params.color), peak * peak * (3.0 - 2.0 * peak));
}
