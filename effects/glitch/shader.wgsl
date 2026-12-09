//! Glitch (design `effects.md` §5.3): around the cut, rows of the picture tear sideways, the
//! colour channels split and blocks of the other side flash in. The cut itself is in the middle of
//! the window. Every random choice comes from `fx_hash` with `fx.seed` and `fx.frame`, so a frame
//! always looks the same. `params.strength` scales the whole effect. Premultiplied throughout.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let p = clamp(fx.progress, 0.0, 1.0);
  let k = sin(p * 3.14159265) * params.strength;
  let frame = f32(fx.frame);
  // Torn rows: a band of rows shifted sideways by a random amount.
  let row = floor(uv.y * 24.0);
  let torn = fx_hash(vec2<f32>(row, frame), fx.seed) < k * 0.6;
  let shift = select(0.0, (fx_hash(vec2<f32>(row + 64.0, frame), fx.seed) - 0.5) * 0.3 * k, torn);
  // Blocks of the other side.
  let block = floor(uv * vec2<f32>(8.0, 6.0));
  let swap = fx_hash(block + vec2<f32>(frame * 8.0, 128.0), fx.seed) < k * 0.35;
  let second = (p >= 0.5) != swap;
  // Colour split along x, in input heights.
  let split = 0.03 * k * fx.size.y / fx.size.x;
  let at = vec2<f32>(uv.x + shift, uv.y);
  var r: vec4<f32>;
  var g: vec4<f32>;
  var b: vec4<f32>;
  if (second) {
    r = fx_sample(src_b, at + vec2<f32>(split, 0.0));
    g = fx_sample(src_b, at);
    b = fx_sample(src_b, at - vec2<f32>(split, 0.0));
  } else {
    r = fx_sample(src, at + vec2<f32>(split, 0.0));
    g = fx_sample(src, at);
    b = fx_sample(src, at - vec2<f32>(split, 0.0));
  }
  return vec4<f32>(r.r, g.g, b.b, max(max(r.a, g.a), b.a));
}
