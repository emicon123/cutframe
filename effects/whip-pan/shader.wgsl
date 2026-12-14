//! Whip pan: the picture flies out sideways and the next clip flies in after it, smeared along the
//! motion like a fast camera pan. Side A (`src`) and side B (`src_b`) sit next to each other on one
//! strip that moves in `params.direction` (0 left, 1 right, 2 up, 3 down) with a cubic ease;
//! twelve taps along the motion give the blur, strongest in the middle of the window.
//! Premultiplied throughout.

/// The unit step from side A to side B on the strip, in UV.
fn whip_dir() -> vec2<f32> {
  switch params.direction {
    case 1u: { return vec2<f32>(-1.0, 0.0); }
    case 2u: { return vec2<f32>(0.0, 1.0); }
    case 3u: { return vec2<f32>(0.0, -1.0); }
    default: { return vec2<f32>(1.0, 0.0); }
  }
}

/// The strip at `uv` moved by `e` (0 shows side A, 1 side B).
fn whip_strip(uv: vec2<f32>, e: f32) -> vec4<f32> {
  let d = whip_dir();
  let s = uv + d * e;
  if (all(s >= vec2<f32>(0.0)) && all(s <= vec2<f32>(1.0))) {
    return fx_sample(src, s);
  }
  return fx_sample(src_b, s - d);
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let p = clamp(fx.progress, 0.0, 1.0);
  let e = select(1.0 - pow(-2.0 * p + 2.0, 3.0) / 2.0, 4.0 * p * p * p, p < 0.5);
  let streak = pow(sin(p * 3.14159265), 2.0) * 0.35;
  var sum = vec4<f32>(0.0);
  for (var i = 0; i < 12; i = i + 1) {
    sum = sum + whip_strip(uv, clamp(e + streak * (f32(i) / 11.0 - 0.5), 0.0, 1.0));
  }
  return sum / 12.0;
}
