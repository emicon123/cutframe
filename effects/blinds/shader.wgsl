//! Blinds: the next clip shows through ten slats that open together, like Venetian blinds.
//! `params.orientation` 0 is horizontal slats (they open downwards), 1 vertical slats (they open
//! to the right). Each slat has a soft edge. Premultiplied throughout.

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let p = clamp(fx.progress, 0.0, 1.0);
  let coord = select(uv.y, uv.x, params.orientation == 1u);
  let f = fract(coord * 10.0);
  let soft = 0.08;
  let edge = p * (1.0 + soft);
  // 1 where the slat is open (side B), 0 where it still covers it (side A).
  let open = 1.0 - smoothstep(edge - soft, edge, f);
  return mix(fx_sample(src, uv), fx_sample(src_b, uv), open);
}
