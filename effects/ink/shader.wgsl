//! Ink (design `effects.md` §5.3): side B (`src_b`) bleeds in from the centre like ink on paper,
//! with a ragged edge from value noise (`fx_hash` with `fx.seed`, so a frame always looks the
//! same) and a dark rim of ink along it. `params.softness` widens the edge (in input heights).
//! Premultiplied throughout.

/// Smooth value noise at `q` (lattice units).
fn ink_noise(q: vec2<f32>) -> f32 {
  let cell = floor(q) + vec2<f32>(256.0);
  let f = fract(q);
  let u = f * f * (vec2<f32>(3.0) - 2.0 * f);
  let a = fx_hash(cell, fx.seed);
  let b = fx_hash(cell + vec2<f32>(1.0, 0.0), fx.seed);
  let c = fx_hash(cell + vec2<f32>(0.0, 1.0), fx.seed);
  let d = fx_hash(cell + vec2<f32>(1.0, 1.0), fx.seed);
  return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

/// Three octaves of noise, 0..1.
fn ink_fbm(q: vec2<f32>) -> f32 {
  return ink_noise(q) * 0.5 + ink_noise(q * 2.03 + vec2<f32>(17.0)) * 0.3 + ink_noise(q * 4.1 + vec2<f32>(41.0)) * 0.2;
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let p = clamp(fx.progress, 0.0, 1.0);
  let aspect = fx.size.x / fx.size.y;
  let q = (uv - vec2<f32>(0.5)) * vec2<f32>(aspect, 1.0);
  // Distance from the centre (the corners at 1) roughened by noise: where the ink arrives.
  let reach = length(q) / length(vec2<f32>(aspect, 1.0) * 0.5);
  let field = reach * 0.65 + ink_fbm(uv * vec2<f32>(aspect, 1.0) * 5.0) * 0.35;
  let soft = max(params.softness, 1e-3);
  let edge = p * (1.0 + soft + 0.02);
  let inked = 1.0 - smoothstep(edge - soft, edge, field);
  // A dark rim just inside the edge.
  let rim = (1.0 - smoothstep(0.0, soft * 0.6 + 0.01, abs(field - edge + soft * 0.5))) * sin(p * 3.14159265);
  let c = mix(fx_sample(src, uv), fx_sample(src_b, uv), inked);
  return vec4<f32>(c.rgb * (1.0 - 0.7 * rim), c.a);
}
