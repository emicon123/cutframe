//! Old film (design `effects.md` §5.3): sepia toning, a per-frame brightness flicker, vertical
//! scratches that jump four times per second, dust specks per frame and a soft vignette.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let aspect = fx.size.x / fx.size.y;
  let frame = f32(fx.frame);
  let base = fx_unpremultiply(fx_sample(src, uv));
  let luma = fx_luma(base.rgb);
  var rgb = mix(base.rgb, luma * vec3<f32>(1.07, 0.84, 0.6), params.sepia);
  rgb = rgb * (1.0 + (fx_hash(vec2<f32>(frame, 5.0), fx.seed) - 0.5) * 0.25 * params.flicker);
  // Scratches: up to three thin vertical lines.
  let jump = floor(fx.time * 4.0);
  for (var i = 0; i < 3; i = i + 1) {
    let k = f32(i);
    if (fx_hash(vec2<f32>(k, jump + 300.0), fx.seed) < params.scratches * 0.8) {
      let at = fx_hash(vec2<f32>(k + 10.0, jump), fx.seed);
      let wide = 0.0012 / aspect;
      let d = abs(uv.x - at);
      let line = 1.0 - smoothstep(wide * 0.5, wide, d);
      let shade = select(0.75, 1.25, fx_hash(vec2<f32>(k + 20.0, jump), fx.seed) < 0.5);
      rgb = mix(rgb, rgb * shade, line);
    }
  }
  // Dust: dark specks in a grid of 40 cells per picture height.
  let q = vec2<f32>(uv.x * aspect, uv.y) * 40.0;
  let cell = floor(q);
  if (fx_hash(cell + vec2<f32>(0.0, frame * 64.0), fx.seed) > 1.0 - 0.02 * params.dust) {
    let centre = vec2<f32>(fx_hash(cell + vec2<f32>(1.0, frame), fx.seed),
                           fx_hash(cell + vec2<f32>(2.0, frame), fx.seed)) * 0.6 + vec2<f32>(0.2);
    let speck = 1.0 - smoothstep(0.08, 0.2, length(q - cell - centre));
    rgb = mix(rgb, vec3<f32>(0.08, 0.06, 0.04), speck);
  }
  let v = length((uv - vec2<f32>(0.5)) * vec2<f32>(aspect, 1.0));
  rgb = rgb * (1.0 - 0.45 * smoothstep(0.4, 1.0, v));
  return fx_premultiply(vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), base.a));
}
