//! Blur dissolve in two half-scale passes (design `effects.md` §5.3): the sides are mixed by
//! `fx.progress` and blurred horizontally (`blur_h`), then vertically (`blur_v`); `fx_main`
//! fades from the sharp mix to the blurred one and back, strongest in the middle of the window.
//! `params.radius` is a fraction of the picture height. Premultiplied throughout.

/// The weight of tap `i` of 6: a gaussian-like fall-off.
fn blur_weight(i: i32) -> f32 {
  return 1.0 - f32(i) / 7.0;
}

/// The radius at this frame, in UV of the input height.
fn blur_radius() -> f32 {
  return params.radius * sin(clamp(fx.progress, 0.0, 1.0) * 3.14159265);
}

fn blur_mixed(uv: vec2<f32>) -> vec4<f32> {
  return mix(fx_sample(src, uv), fx_sample(src_b, uv), clamp(fx.progress, 0.0, 1.0));
}

fn blur_h(uv: vec2<f32>) -> vec4<f32> {
  let step_uv = blur_radius() / 6.0 * fx.size.y / fx.size.x;
  var sum = blur_mixed(uv) * 2.0;
  var weight = 2.0;
  for (var i = 1; i <= 6; i = i + 1) {
    let offset = vec2<f32>(step_uv * f32(i), 0.0);
    let w = blur_weight(i);
    sum = sum + (blur_mixed(uv + offset) + blur_mixed(uv - offset)) * w;
    weight = weight + 2.0 * w;
  }
  return sum / weight;
}

fn blur_v(uv: vec2<f32>) -> vec4<f32> {
  let step_uv = blur_radius() / 6.0;
  var sum = fx_sample(prev, uv) * 2.0;
  var weight = 2.0;
  for (var i = 1; i <= 6; i = i + 1) {
    let offset = vec2<f32>(0.0, step_uv * f32(i));
    let w = blur_weight(i);
    sum = sum + (fx_sample(prev, uv + offset) + fx_sample(prev, uv - offset)) * w;
    weight = weight + 2.0 * w;
  }
  return sum / weight;
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let amount = clamp(sin(clamp(fx.progress, 0.0, 1.0) * 3.14159265) * 2.0, 0.0, 1.0);
  return mix(blur_mixed(uv), fx_sample(prev, uv), amount);
}
