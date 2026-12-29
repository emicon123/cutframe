//! Cutout (F4.01, F4.02, design `local-cutout.md` §6.2): keeps the picture where the clip's matte is.
//! `feather` averages the matte over a disc of that radius (input heights), then `shift` moves the
//! levels of its soft edge: above 0 the subject grows, below 0 it shrinks. Premultiplied, so the
//! whole pixel is scaled.

fn cutout_matte(uv: vec2<f32>) -> f32 {
  if (params.feather <= 0.0) {
    return fx_matte(uv);
  }
  let radius = vec2<f32>(fx.size.y / fx.size.x, 1.0) * params.feather;
  var sum = 0.0;
  // A spiral that covers the disc evenly (golden angle).
  for (var i = 0; i < 12; i = i + 1) {
    let r = sqrt((f32(i) + 0.5) / 12.0);
    let angle = f32(i) * 2.3999632;
    sum = sum + fx_matte(uv + vec2<f32>(cos(angle), sin(angle)) * r * radius);
  }
  return sum / 12.0;
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let low = max(-params.shift, 0.0);
  let high = 1.0 - max(params.shift, 0.0);
  var a = clamp((cutout_matte(uv) - low) / max(high - low, 0.01), 0.0, 1.0);
  if (params.invert != 0u) {
    a = 1.0 - a;
  }
  return fx_sample(src, uv) * a;
}
