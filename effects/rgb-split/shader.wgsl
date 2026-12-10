//! RGB split (design `effects.md` §5.3): red moves one way and blue the other along `angle`,
//! `distance` input heights apart; `wobble` makes the distance flutter over time.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let aspect = fx.size.x / fx.size.y;
  let flutter = 1.0 + params.wobble * (fx_hash(vec2<f32>(f32(fx.frame), 3.0), fx.seed) * 2.0 - 1.0);
  let a = radians(params.angle);
  let offset = vec2<f32>(cos(a) / aspect, sin(a)) * params.distance * flutter;
  let r = fx_sample(src, uv + offset);
  let g = fx_sample(src, uv);
  let b = fx_sample(src, uv - offset);
  return vec4<f32>(r.r, g.g, b.b, max(max(r.a, g.a), b.a));
}
