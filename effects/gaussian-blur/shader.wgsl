//! Blur in two half-scale passes (design `effects.md` §5.3): horizontal, vertical, then the
//! wrapper's `fx_main` hands the previous pass's result on. Premultiplied throughout.

/// 12 taps along `dir`; `radius` is a fraction of the picture height, so the UV distance is the
/// radius itself and the pass scale does not change the look.
fn blur_axis(uv: vec2<f32>, dir: vec2<f32>) -> vec4<f32> {
  let step_uv = params.radius / 6.0;
  var sum = fx_sample(prev, uv) * 2.0;
  var weight = 2.0;
  for (var i = 1; i <= 6; i = i + 1) {
    let offset = dir * step_uv * f32(i);
    // `soft` (option 0) falls off like a gaussian; `hard` (option 1) is an even box average.
    let tap = select(1.0, 1.0 - f32(i) / 7.0, params.mode == 0u);
    sum = sum + fx_sample(prev, uv + offset) * tap;
    sum = sum + fx_sample(prev, uv - offset) * tap;
    weight = weight + 2.0 * tap;
  }
  return sum / weight;
}

fn blur_h(uv: vec2<f32>) -> vec4<f32> {
  return blur_axis(uv, vec2<f32>(1.0, 0.0));
}

fn blur_v(uv: vec2<f32>) -> vec4<f32> {
  return blur_axis(uv, vec2<f32>(0.0, 1.0));
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  return fx_sample(prev, uv);
}
