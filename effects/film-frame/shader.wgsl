//! Film strip (F2.43, design `effects.md` §5.3): bands `width` input heights wide on the left
//! and right in `colour`, with rounded sprocket holes; the picture shrinks evenly to fit
//! between the bands and the strip fills above and below it. Premultiplied throughout.

fn film_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
  let q = abs(p) - b + vec2<f32>(r);
  return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let aspect = fx.size.x / fx.size.y;
  let w = params.width;
  let aa = fx.texel.y;
  let shrink = aspect / max(aspect - 2.0 * w, 0.1);
  let at = vec2<f32>(0.5) + (uv - vec2<f32>(0.5)) * shrink;
  let p = (at - vec2<f32>(0.5)) * vec2<f32>(aspect, 1.0);
  let inside = 1.0 - smoothstep(-aa * shrink, aa * shrink, film_box(p, vec2<f32>(aspect * 0.5, 0.5), 0.015));
  let picture = fx_sample(src, at) * inside;
  let strip = vec4<f32>(params.colour.rgb * params.colour.a, params.colour.a);
  var out = picture + strip * (1.0 - inside);
  if (params.holes != 0u) {
    // Holes every 0.1 input heights, centred in each band.
    let x = uv.x * aspect;
    let band_x = select(aspect - w * 0.5, w * 0.5, x < aspect * 0.5);
    let pitch = 0.1;
    let y = uv.y - pitch * (floor(uv.y / pitch) + 0.5);
    let hole = 1.0 - smoothstep(-aa, aa, film_box(vec2<f32>(x - band_x, y), vec2<f32>(w * 0.22, pitch * 0.28), 0.008));
    out = mix(out, vec4<f32>(0.92, 0.92, 0.9, 1.0), hole * (1.0 - inside));
  }
  return out;
}
