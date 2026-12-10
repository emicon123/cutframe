//! Digital glitch (design `effects.md` §5.3): rows of blocks tear sideways, the colour channels
//! split and a few blocks invert. The pattern changes `speed` times per second; every random
//! choice comes from `fx_hash` with `fx.seed`. Premultiplied throughout.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let k = params.amount;
  let step = floor(fx.time * params.speed);
  let aspect = fx.size.x / fx.size.y;
  // Torn rows: a random band of rows shifted sideways.
  let row = floor(uv.y / params.blockSize);
  let torn = fx_hash(vec2<f32>(row, step), fx.seed) < k * 0.5;
  let shift = select(0.0, (fx_hash(vec2<f32>(row + 512.0, step), fx.seed) - 0.5) * 0.25 * k, torn);
  // Channel split along x, in input heights; wider on torn rows.
  let split = (0.006 + select(0.0, 0.02, torn)) * k / aspect;
  let at = vec2<f32>(uv.x + shift, uv.y);
  let r = fx_sample(src, at + vec2<f32>(split, 0.0));
  let g = fx_sample(src, at);
  let b = fx_sample(src, at - vec2<f32>(split, 0.0));
  var out = vec4<f32>(r.r, g.g, b.b, max(max(r.a, g.a), b.a));
  // A few blocks invert.
  let block = floor(vec2<f32>(uv.x * aspect, uv.y) / (params.blockSize * 2.0));
  if (fx_hash(block + vec2<f32>(step * 7.0, 1024.0), fx.seed) < k * 0.06) {
    out = vec4<f32>(vec3<f32>(out.a) - out.rgb, out.a);
  }
  return out;
}
