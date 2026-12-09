//! Dip through a colour (design `effects.md` §5.3): side A (`src`) fades into `params.color` over
//! the first half of the window, the colour fades into side B (`src_b`) over the second half.
//! Inputs and the result are premultiplied; the colour parameter is straight alpha.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let p = clamp(fx.progress, 0.0, 1.0);
  let colour = fx_premultiply(params.color);
  if (p < 0.5) {
    return mix(fx_sample(src, uv), colour, p * 2.0);
  }
  return mix(colour, fx_sample(src_b, uv), p * 2.0 - 1.0);
}
