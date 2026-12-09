//! Spin (design `effects.md` §5.3): side A (`src`) turns half a turn away while side B (`src_b`)
//! turns in from half a turn, both magnified a little in the middle; the corners the rotation
//! uncovers show the picture mirrored. `params.direction` 0 is clockwise, 1 counterclockwise.
//! The sides cross over the middle of the window. Premultiplied throughout.

/// Mirrored repeat of `x` into 0..=1.
fn spin_mirror(x: vec2<f32>) -> vec2<f32> {
  return vec2<f32>(1.0) - abs(fract(x * 0.5) * 2.0 - vec2<f32>(1.0));
}

/// `t` at `uv` turned clockwise by `angle` radians and magnified by `scale` about the centre,
/// in input heights so the picture keeps its shape.
fn spin_sample(t: texture_2d<f32>, uv: vec2<f32>, angle: f32, scale: f32) -> vec4<f32> {
  let aspect = fx.size.x / fx.size.y;
  let q = (uv - vec2<f32>(0.5)) * vec2<f32>(aspect, 1.0) / scale;
  // The output point shows the source point turned back by `angle` (y points down).
  let c = cos(angle);
  let s = sin(angle);
  let r = vec2<f32>(c * q.x + s * q.y, -s * q.x + c * q.y);
  return fx_sample(t, spin_mirror(r / vec2<f32>(aspect, 1.0) + vec2<f32>(0.5)));
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let p = clamp(fx.progress, 0.0, 1.0);
  let e = p * p * (3.0 - 2.0 * p);
  let turn = select(1.0, -1.0, params.direction == 1u) * 3.14159265;
  let scale = 1.0 + 0.5 * sin(p * 3.14159265);
  let a = spin_sample(src, uv, e * turn, scale);
  let b = spin_sample(src_b, uv, (e - 1.0) * turn, scale);
  return mix(a, b, smoothstep(0.3, 0.7, p));
}
