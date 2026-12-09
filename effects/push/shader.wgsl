//! Push (design `effects.md` §5.3): side B (`src_b`) pushes side A (`src`) out of the frame in
//! `params.direction` (0 left, 1 right, 2 up, 3 down), both moving together with an ease in and
//! out. Premultiplied throughout.

/// The unit motion of the direction, in UV.
fn push_motion() -> vec2<f32> {
  var motion = vec2<f32>(-1.0, 0.0);
  switch params.direction {
    case 1u: { motion = vec2<f32>(1.0, 0.0); }
    case 2u: { motion = vec2<f32>(0.0, -1.0); }
    case 3u: { motion = vec2<f32>(0.0, 1.0); }
    default: {}
  }
  return motion;
}

/// `t` at `uv`, transparent outside the picture.
fn push_sample(t: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {
  if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) {
    return vec4<f32>(0.0);
  }
  return fx_sample(t, uv);
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let p = clamp(fx.progress, 0.0, 1.0);
  let e = p * p * (3.0 - 2.0 * p);
  let m = push_motion();
  let a = push_sample(src, uv - e * m);
  let b = push_sample(src_b, uv + (1.0 - e) * m);
  return b + a * (1.0 - b.a);
}
