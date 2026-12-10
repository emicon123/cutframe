//! Zoom pulse (design `effects.md` §5.3): the picture scales up around `center` and back,
//! `rate` times per second. `beat` jumps in and eases out (a punch on the beat); `smooth`
//! breathes in and out evenly.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let f = fract(fx.time * params.rate);
  let beat = pow(1.0 - f, 3.0);
  let smooth_pulse = 0.5 - 0.5 * cos(f * 6.28318531);
  let pulse = select(smooth_pulse, beat, params.shape == 0u);
  let scale = 1.0 + params.amount * pulse;
  return fx_sample(src, (uv - params.center) / scale + params.center);
}
