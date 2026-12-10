//! Blur or pixelate a region (F2.42, design `effects.md` §5.3): two half-scale blur passes
//! (as `gaussian-blur`, radius `strength`), then `fx_main` puts the blurred picture, or square
//! cells `strength` input heights wide (`mosaic`), inside an ellipse or rectangle around
//! `center`. `width` and `height` are fractions of the picture; `feather` softens the edge by
//! that many input heights; `invert` treats the outside instead. Premultiplied throughout.

fn privacy_axis(uv: vec2<f32>, dir: vec2<f32>) -> vec4<f32> {
  let step_uv = dir * params.strength / 6.0;
  var sum = fx_sample(prev, uv) * 2.0;
  var weight = 2.0;
  for (var i = 1; i <= 6; i = i + 1) {
    let tap = 1.0 - f32(i) / 7.0;
    let offset = step_uv * f32(i);
    sum = sum + (fx_sample(prev, uv + offset) + fx_sample(prev, uv - offset)) * tap;
    weight = weight + 2.0 * tap;
  }
  return sum / weight;
}

fn blur_h(uv: vec2<f32>) -> vec4<f32> {
  if (params.mode != 0u) {
    return fx_sample(prev, uv);
  }
  return privacy_axis(uv, vec2<f32>(fx.size.y / fx.size.x, 0.0));
}

fn blur_v(uv: vec2<f32>) -> vec4<f32> {
  if (params.mode != 0u) {
    return fx_sample(prev, uv);
  }
  return privacy_axis(uv, vec2<f32>(0.0, 1.0));
}

/// Signed distance to the shape in input heights: negative inside.
fn privacy_distance(uv: vec2<f32>) -> f32 {
  let scale = vec2<f32>(fx.size.x / fx.size.y, 1.0);
  let half_size = vec2<f32>(params.width, params.height) * 0.5 * scale;
  let p = (uv - params.center) * scale;
  if (params.shape == 0u) {
    let e = length(p / max(half_size, vec2<f32>(1e-4)));
    return (e - 1.0) * min(half_size.x, half_size.y);
  }
  let q = abs(p) - half_size;
  return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0);
}

fn fx_main(uv: vec2<f32>) -> vec4<f32> {
  let base = fx_sample(src, uv);
  var hidden: vec4<f32>;
  if (params.mode == 0u) {
    hidden = fx_sample(prev, uv);
  } else {
    let scale = vec2<f32>(fx.size.x / fx.size.y, 1.0);
    let centre = (floor(uv * scale / params.strength) + vec2<f32>(0.5)) * params.strength / scale;
    hidden = fx_sample(src, centre);
  }
  let edge = max(params.feather, fx.texel.y);
  var inside = 1.0 - smoothstep(-edge * 0.5, edge * 0.5, privacy_distance(uv));
  if (params.invert != 0u) {
    inside = 1.0 - inside;
  }
  return mix(base, hidden, inside);
}
