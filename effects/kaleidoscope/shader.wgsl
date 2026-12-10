//! Kaleidoscope (design `effects.md` §5.3): the angle around `center` is folded into one wedge
//! of 360° / `segments`, mirrored at its middle, so the wedge repeats seamlessly; `spin` turns
//! the pattern over time.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let aspect = fx.size.x / fx.size.y;
  let p = (uv - params.center) * vec2<f32>(aspect, 1.0);
  let r = length(p) / params.zoom;
  let wedge = 6.28318531 / f32(max(params.segments, 2));
  var a = atan2(p.y, p.x) - radians(params.angle + params.spin * fx.time);
  a = a - wedge * floor(a / wedge);
  a = abs(a - wedge * 0.5);
  let q = vec2<f32>(cos(a), sin(a)) * r;
  // Mirror back into the picture instead of smearing the edge.
  var at = params.center + q / vec2<f32>(aspect, 1.0);
  at = abs(at);
  at = select(at, vec2<f32>(2.0) - at, at > vec2<f32>(1.0));
  return fx_sample(src, at);
}
