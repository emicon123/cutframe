//! Light leaks (design `effects.md` §5.3): two soft blobs of `colour` drift along the left and
//! right edges and add to the picture as a screen blend; `speed` scales their drift.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let aspect = fx.size.x / fx.size.y;
  let t = fx.time * params.speed;
  let phase = fx_hash(vec2<f32>(1.0, 2.0), fx.seed) * 6.28318531;
  let p = vec2<f32>(uv.x * aspect, uv.y);
  let a = vec2<f32>(0.1 * aspect + 0.15 * sin(t * 1.3 + phase), 0.3 + 0.35 * sin(t * 0.7 + phase * 2.0));
  let b = vec2<f32>(0.9 * aspect + 0.15 * cos(t * 1.1 + phase), 0.7 + 0.3 * cos(t * 0.9 + phase));
  let ga = exp(-dot(p - a, p - a) / 0.12);
  let gb = exp(-dot(p - b, p - b) / 0.08) * 0.8;
  let edge = 0.25 * (1.0 - smoothstep(0.0, 0.35 * aspect, min(p.x, aspect - p.x)));
  let leak = clamp((ga + gb + edge) * params.amount, 0.0, 1.0);
  let tint = mix(params.colour.rgb, vec3<f32>(1.0, 0.95, 0.8), 0.6 * gb);
  let base = fx_unpremultiply(fx_sample(src, uv));
  let rgb = vec3<f32>(1.0) - (vec3<f32>(1.0) - base.rgb) * (vec3<f32>(1.0) - tint * leak * params.colour.a);
  return fx_premultiply(vec4<f32>(rgb, base.a));
}
