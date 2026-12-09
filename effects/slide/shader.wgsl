//! Slide (design `effects.md` §5.3): side B (`src_b`) slides in over side A (`src`), moving in
//! `params.direction` (0 left, 1 right, 2 up, 3 down) with an ease in and out; side A stays.
//! Premultiplied throughout.

/// The unit motion of the direction, in UV.
fn slide_motion() -> vec2<f32> {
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
fn slide_sample(t: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {
  if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) {
    return vec4<f32>(0.0);
  }
  return fx_sample(t, uv);
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let p = clamp(fx.progress, 0.0, 1.0);
  let e = p * p * (3.0 - 2.0 * p);
  // B starts one picture away against the motion and arrives at its place.
  let b = slide_sample(src_b, uv + (1.0 - e) * slide_motion());
  let a = fx_sample(src, uv);
  return b + a * (1.0 - b.a);
}
