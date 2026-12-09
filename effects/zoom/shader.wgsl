//! Zoom (design `effects.md` §5.3). `in` (option 0): side A (`src`) zooms in towards the viewer
//! while side B (`src_b`) settles from a close-up to its own size. `out` (option 1): side A
//! shrinks away over side B, which pulls back from a close-up. Eight taps of radial blur along the
//! zoom give the motion its speed; the sides cross over the middle of the window. Premultiplied
//! throughout.

/// `t` scaled by `scale` about the centre, blurred along the zoom by `streak` (a scale
/// difference), transparent outside the picture.
fn zoom_sample(t: texture_2d<f32>, uv: vec2<f32>, scale: f32, streak: f32) -> vec4<f32> {
  var sum = vec4<f32>(0.0);
  for (var i = 0; i < 8; i = i + 1) {
    let s = max(scale + streak * (f32(i) / 7.0 - 0.5), 1e-3);
    let at = (uv - vec2<f32>(0.5)) / s + vec2<f32>(0.5);
    if (all(at >= vec2<f32>(0.0)) && all(at <= vec2<f32>(1.0))) {
      sum = sum + fx_sample(t, at);
    }
  }
  return sum / 8.0;
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let p = clamp(fx.progress, 0.0, 1.0);
  let speed = sin(p * 3.14159265) * 0.25;
  if (params.mode == 1u) {
    let b = zoom_sample(src_b, uv, mix(1.6, 1.0, p), speed);
    let a = zoom_sample(src, uv, mix(1.0, 0.3, p), speed) * (1.0 - smoothstep(0.4, 0.8, p));
    return a + b * (1.0 - a.a);
  }
  let blend = smoothstep(0.35, 0.65, p);
  let a = zoom_sample(src, uv, mix(1.0, 2.5, p), speed);
  let b = zoom_sample(src_b, uv, mix(1.6, 1.0, p), speed);
  return mix(a, b, blend);
}
