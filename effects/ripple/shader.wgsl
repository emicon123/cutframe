//! Ripple: rings spread from the centre like a stone dropped in water, bending the picture, and
//! the next clip shows through as they calm down. Distances are in input heights so the rings stay
//! round. Premultiplied throughout.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let p = clamp(fx.progress, 0.0, 1.0);
  let aspect = fx.size.x / fx.size.y;
  let q = (uv - vec2<f32>(0.5)) * vec2<f32>(aspect, 1.0);
  let r = length(q);
  let k = sin(p * 3.14159265);
  let wave = sin(r * 45.0 - p * 35.0) * 0.025 * k;
  let dir = select(vec2<f32>(0.0), q / r, r > 1e-4);
  let at = uv + dir * wave / vec2<f32>(aspect, 1.0);
  return mix(fx_sample(src, at), fx_sample(src_b, at), smoothstep(0.25, 0.75, p));
}
