//! Pixelize: the picture breaks into ever larger square blocks, the cut happens behind the biggest
//! ones in the middle of the window, and the next clip sharpens back out of them. `params.size` is
//! the largest block in input heights. Premultiplied throughout.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let p = clamp(fx.progress, 0.0, 1.0);
  let block = params.size * (1.0 - abs(2.0 * p - 1.0));
  var at = uv;
  // Below one pixel the blocks are the picture itself.
  if (block * fx.size.y >= 1.0) {
    let cell = vec2<f32>(block * fx.size.y / fx.size.x, block);
    at = (floor(uv / cell) + vec2<f32>(0.5)) * cell;
  }
  return mix(fx_sample(src, at), fx_sample(src_b, at), smoothstep(0.4, 0.6, p));
}
