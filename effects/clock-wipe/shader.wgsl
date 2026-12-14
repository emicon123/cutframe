//! Clock wipe: a hand sweeps round from twelve o'clock and reveals the next clip behind it.
//! `params.direction` 0 is clockwise, 1 counterclockwise. The angle is measured in input heights
//! so the sweep is even on any aspect ratio; the edge is slightly soft. Premultiplied throughout.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let p = clamp(fx.progress, 0.0, 1.0);
  let q = (uv - vec2<f32>(0.5)) * vec2<f32>(fx.size.x / fx.size.y, 1.0);
  // 0 at twelve o'clock, growing clockwise (y points down), in turns.
  var turn = fract(atan2(q.x, -q.y) / 6.28318531 + 1.0);
  if (params.direction == 1u) {
    turn = 1.0 - turn;
  }
  let soft = 0.01;
  let edge = p * (1.0 + soft);
  let swept = 1.0 - smoothstep(edge - soft, edge, turn);
  return mix(fx_sample(src, uv), fx_sample(src_b, uv), swept);
}
