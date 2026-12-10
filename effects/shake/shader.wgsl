//! Shake (design `effects.md` §5.3): smooth random sideways, vertical and tilt offsets from
//! `fx_hash` over the clip time, so a frame always looks the same. The picture is zoomed in by
//! twice the distance (and a little more per degree of tilt), so no edge comes into view.

/// Smooth noise in -1..1: random values at whole `t`, eased in between; `k` picks the channel.
fn shake_noise(t: f32, k: f32) -> f32 {
  let i = floor(t);
  let f = t - i;
  let a = fx_hash(vec2<f32>(i, k), fx.seed);
  let b = fx_hash(vec2<f32>(i + 1.0, k), fx.seed);
  return mix(a, b, f * f * (3.0 - 2.0 * f)) * 2.0 - 1.0;
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let aspect = fx.size.x / fx.size.y;
  let t = fx.time * params.speed;
  let offset = vec2<f32>(shake_noise(t, 11.0), shake_noise(t, 23.0)) * params.amount;
  let angle = radians(shake_noise(t, 37.0) * params.rotation);
  let zoom = 1.0 + 2.0 * params.amount + 0.02 * params.rotation;
  var p = (uv - vec2<f32>(0.5)) * vec2<f32>(aspect, 1.0);
  let c = cos(angle);
  let s = sin(angle);
  p = vec2<f32>(c * p.x - s * p.y, s * p.x + c * p.y) / zoom + offset;
  return fx_sample(src, p / vec2<f32>(aspect, 1.0) + vec2<f32>(0.5));
}
