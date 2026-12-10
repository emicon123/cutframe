//! Border (F2.43, design `effects.md` §5.3): a `colour` border `width` input heights wide along
//! the edges, with corners rounded by `corner` input heights (outside them the clip becomes
//! transparent). With `fit` the picture shrinks to fit inside the border; without it the border
//! covers the picture's edges. Premultiplied throughout.

/// Signed distance to a rounded box of half size `b` and corner radius `r`: negative inside.
fn border_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
  let q = abs(p) - b + vec2<f32>(r);
  return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let scale = vec2<f32>(fx.size.x / fx.size.y, 1.0);
  let half_size = scale * 0.5;
  let w = min(params.width, 0.49);
  let p = (uv - vec2<f32>(0.5)) * scale;
  let aa = fx.texel.y;
  let corner = min(params.corner, 0.5);
  let outer = 1.0 - smoothstep(-aa, aa, border_box(p, half_size, corner));
  let inner_half = half_size - vec2<f32>(w);
  let inner = 1.0 - smoothstep(-aa, aa, border_box(p, inner_half, max(corner - w, 0.0)));
  var at = uv;
  if (params.fit != 0u) {
    at = vec2<f32>(0.5) + (uv - vec2<f32>(0.5)) * half_size / max(inner_half, vec2<f32>(1e-4));
  }
  let picture = fx_sample(src, at) * inner;
  let colour = vec4<f32>(params.colour.rgb * params.colour.a, params.colour.a);
  return picture + colour * max(outer - inner, 0.0);
}
