//! VHS (design `effects.md` §5.3): line wobble, a rolling tracking band, horizontal colour
//! bleed, softer saturation, scan lines (240 per picture height) and per-frame noise.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let k = params.amount;
  let frame = f32(fx.frame);
  let line = floor(uv.y * 240.0);
  var x = uv.x;
  x = x + (fx_hash(vec2<f32>(line, frame), fx.seed) - 0.5) * 0.003 * k;
  x = x + sin(uv.y * 12.0 + fx.time * 2.0) * 0.002 * k;
  // Tracking band rolling up the picture every few seconds.
  let band = 1.0 - fract(fx.time * 0.15);
  let near = 1.0 - smoothstep(0.0, 0.04, abs(uv.y - band));
  x = x + near * (fx_hash(vec2<f32>(line, frame + 77.0), fx.seed) - 0.3) * 0.03 * k;
  let at = vec2<f32>(x, uv.y);
  let bleed = 0.006 * k;
  let base = fx_unpremultiply(fx_sample(src, at));
  let r = fx_unpremultiply(fx_sample(src, at + vec2<f32>(bleed, 0.0))).r;
  let b = fx_unpremultiply(fx_sample(src, at - vec2<f32>(bleed, 0.0))).b;
  var rgb = vec3<f32>(r, base.g, b);
  rgb = fx_saturation(rgb, 1.0 - 0.3 * k) * vec3<f32>(1.04, 1.0, 0.96);
  rgb = rgb + vec3<f32>(near * 0.15 * k);
  let scan = 0.5 + 0.5 * sin(uv.y * 240.0 * 6.28318531);
  rgb = rgb * (1.0 - params.scanlines * 0.3 * scan);
  let grain = fx_hash(uv * fx.size, fx.seed + fx.frame) - 0.5;
  rgb = rgb + vec3<f32>(grain * params.noise * 0.25);
  return fx_premultiply(vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), base.a));
}
