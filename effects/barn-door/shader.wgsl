//! Barn door: the picture splits down the middle and both halves slide apart like doors, showing
//! the next clip behind them. `params.orientation` 0 splits it vertically (the doors open left and
//! right), 1 horizontally (up and down). Cubic ease. Premultiplied throughout.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let p = clamp(fx.progress, 0.0, 1.0);
  let e = select(1.0 - pow(-2.0 * p + 2.0, 3.0) / 2.0, 4.0 * p * p * p, p < 0.5);
  let horizontal = params.orientation == 1u;
  let c = select(uv.x, uv.y, horizontal);
  // The door this point is on, moved half a picture outwards at the end.
  let s = select(c - 0.5 * e, c + 0.5 * e, c < 0.5);
  let on_door = select(s > 0.5, s < 0.5, c < 0.5);
  if (!on_door) {
    return fx_sample(src_b, uv);
  }
  let at = select(vec2<f32>(s, uv.y), vec2<f32>(uv.x, s), horizontal);
  // A thin shade on the doors' inner edges gives them some depth.
  let edge = abs(s - 0.5);
  let shade = mix(0.6, 1.0, smoothstep(0.0, 0.03, edge));
  let a = fx_sample(src, at);
  return vec4<f32>(a.rgb * select(1.0, shade, e > 0.0), a.a);
}
