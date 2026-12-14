//! Mosaic: the picture is cut into square tiles that each turn into the next clip at their own
//! random moment, with a short fade. Eight rows of tiles, as many columns as fit squares. The
//! order comes from `fx_hash` with `fx.seed` only, so it stays the same on every frame of the
//! window. Premultiplied throughout.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let p = clamp(fx.progress, 0.0, 1.0);
  let rows = 8.0;
  let cols = max(1.0, round(rows * fx.size.x / fx.size.y));
  let tile = floor(uv * vec2<f32>(cols, rows));
  let start = fx_hash(tile + vec2<f32>(7.0, 3.0), fx.seed) * 0.75;
  let turned = smoothstep(0.0, 1.0, clamp((p - start) / 0.25, 0.0, 1.0));
  return mix(fx_sample(src, uv), fx_sample(src_b, uv), turned);
}
